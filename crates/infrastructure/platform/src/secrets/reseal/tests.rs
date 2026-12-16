use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

use base64::{Engine as _, engine::general_purpose};

use super::columns::{Bind, Framing};
use super::*;
use crate::secrets::{binding, envelope};

const KEY: [u8; 32] = [7; 32];
const OTHER: [u8; 32] = [8; 32];

fn column(table: &str, col: &str) -> &'static Column {
    COLUMNS
        .iter()
        .find(|c| c.table == table && c.column == col)
        .unwrap_or_else(|| panic!("no column {table}.{col}"))
}

fn row(id: u128, value: Vec<u8>) -> Stored {
    Stored {
        id: Uuid::from_u128(id),
        value,
        scope: Uuid::from_u128(1000 + id),
        label: None,
        version: None,
    }
}

/// Opens `value` as `row`'s, bound only: what a reader of a bound value does.
fn opens_bound_as(column: &Column, row: &Stored, value: &[u8], version: Option<i16>) -> Vec<u8> {
    let label = row.label.as_deref().unwrap_or_default();
    match column.framing {
        Framing::WorkspaceSecret => {
            let text = std::str::from_utf8(value).unwrap();
            assert!(text.starts_with(binding::WORKSPACE_BOUND_PREFIX));
            binding::open_workspace_secret(&KEY, row.scope, label, text)
                .unwrap()
                .into_bytes()
        }
        Framing::OrgSecret => {
            assert_eq!(version, Some(binding::ORG_BOUND_VERSION));
            binding::open_org_secret(&KEY, version.unwrap(), row.scope, label, value).unwrap()
        }
        Framing::Envelope(bind) => {
            let at = bind.binding(row.scope, row.label.as_deref());
            assert!(envelope::open_with_key(&KEY, value).is_err(), "not unbound");
            envelope::open_bound_with_key(&KEY, value, at.associated_data()).unwrap()
        }
        Framing::Versioned(bind) => {
            assert_eq!(value[0], 2);
            let at = bind.binding(row.scope, row.label.as_deref());
            envelope::open_bound_with_key(&KEY, &value[1..], at.associated_data()).unwrap()
        }
    }
}

/// An unbound value of `column` for `row`, sealed under `key`, as the writers
/// stored it before step two.
fn unbound(column: &Column, row: &mut Stored, key: &[u8; 32], plaintext: &str) {
    if column.label.is_some() {
        row.label = Some(format!("name-{}", row.id.as_u128()));
    }
    let blob = envelope::seal_with_key(key, plaintext.as_bytes()).unwrap();
    row.value = match column.framing {
        Framing::WorkspaceSecret => general_purpose::STANDARD.encode(&blob).into_bytes(),
        Framing::OrgSecret => {
            row.version = Some(binding::ORG_UNBOUND_VERSION);
            blob
        }
        Framing::Envelope(_) => blob,
        Framing::Versioned(_) => [vec![1u8], blob].concat(),
    };
}

#[test]
fn every_column_is_bound_under_its_own_name() {
    let mut seen = HashSet::new();
    for column in COLUMNS {
        assert!(seen.insert(column.name()), "{} twice", column.name());
        let bind = match column.framing {
            Framing::Envelope(bind) | Framing::Versioned(bind) => bind,
            Framing::WorkspaceSecret | Framing::OrgSecret => continue,
        };
        assert_eq!(
            matches!(bind, Bind::Role(_)),
            column.label.is_some(),
            "{}",
            column.name()
        );
        let aad = bind
            .binding(Uuid::nil(), Some("r"))
            .associated_data()
            .to_vec();
        let domain = format!("oxy/bound/v2/{}\0", column.name());
        assert!(
            aad.starts_with(domain.as_bytes()),
            "{} binds as another column",
            column.name()
        );
    }
}

/// Every framing: an unbound value becomes bound to its row, with the same
/// plaintext; the result is bound (skipped next time); a value under another
/// key does not open and is not resealed.
#[test]
fn an_unbound_value_becomes_bound_to_its_row_and_then_is_skipped() {
    for column in COLUMNS {
        let mut stored = row(3, Vec::new());
        unbound(column, &mut stored, &KEY, "s3cret");
        let Decision::Reseal(new) = decide(&KEY, column.framing, &stored).unwrap() else {
            panic!("{}: an unbound value is resealed", column.name());
        };
        assert_eq!(
            opens_bound_as(column, &stored, &new.value, new.version),
            b"s3cret",
            "{}",
            column.name()
        );

        let resealed = Stored {
            value: new.value.clone(),
            version: new.version,
            ..stored.clone()
        };
        assert_eq!(
            decide(&KEY, column.framing, &resealed).unwrap(),
            Decision::AlreadyBound,
            "{}",
            column.name()
        );
        // Bound to this row: as another row's it opens neither way.
        let elsewhere = Stored {
            scope: Uuid::from_u128(99),
            ..resealed
        };
        assert_eq!(
            decide(&KEY, column.framing, &elsewhere).unwrap(),
            Decision::DoesNotOpen,
            "{}",
            column.name()
        );

        let mut foreign = row(4, Vec::new());
        unbound(column, &mut foreign, &OTHER, "s3cret");
        assert_eq!(
            decide(&KEY, column.framing, &foreign).unwrap(),
            Decision::DoesNotOpen,
            "{}",
            column.name()
        );
    }
}

#[test]
fn values_that_are_not_sealed_do_not_open() {
    let garbage = row(5, b"not a sealed value".to_vec());
    for column in COLUMNS {
        assert_eq!(
            decide(&KEY, column.framing, &garbage).unwrap(),
            Decision::DoesNotOpen,
            "{}",
            column.name()
        );
    }
}

/// A map in place of Postgres. `rotate_on_swap` names rows a concurrent writer
/// rewrites between the re-seal's read and its write.
#[derive(Default)]
struct Memory {
    rows: Mutex<HashMap<String, BTreeMap<Uuid, Stored>>>,
    absent: HashSet<&'static str>,
    rotate_on_swap: HashSet<Uuid>,
    pages: Mutex<u32>,
}

impl Memory {
    fn insert(&self, column: &Column, row: Stored) {
        self.rows
            .lock()
            .unwrap()
            .entry(column.name())
            .or_default()
            .insert(row.id, row);
    }

    fn get(&self, column: &Column, id: u128) -> Stored {
        self.rows.lock().unwrap()[&column.name()][&Uuid::from_u128(id)].clone()
    }
}

impl Store for Memory {
    async fn table_exists(&self, table: &str) -> Result<bool, OxyError> {
        Ok(!self.absent.contains(table))
    }

    async fn page(
        &self,
        column: &Column,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<Vec<Stored>, OxyError> {
        *self.pages.lock().unwrap() += 1;
        let rows = self.rows.lock().unwrap();
        let Some(table) = rows.get(&column.name()) else {
            return Ok(Vec::new());
        };
        Ok(table
            .values()
            .filter(|r| after.is_none_or(|a| r.id > a))
            .take(limit as usize)
            .cloned()
            .collect())
    }

    async fn swap(&self, column: &Column, row: &Stored, new: &Resealed) -> Result<bool, OxyError> {
        let mut rows = self.rows.lock().unwrap();
        let current = rows
            .get_mut(&column.name())
            .unwrap()
            .get_mut(&row.id)
            .unwrap();
        if self.rotate_on_swap.contains(&row.id) {
            current.value = b"rotated meanwhile".to_vec();
        }
        if current != row {
            return Ok(false);
        }
        current.value = new.value.clone();
        current.version = new.version.or(current.version);
        Ok(true)
    }
}

fn counts(report: &Report, column: &Column) -> (u64, u64, u64, u64) {
    let c = report
        .columns
        .iter()
        .find(|c| c.column == column.name())
        .unwrap();
    (c.resealed, c.already_bound, c.failed, c.changed)
}

fn options(batch_size: u32) -> Options {
    Options {
        batch_size,
        dry_run: false,
    }
}

/// Five unbound rows, one under another key, across pages of two: the four
/// that open are bound, the fifth is counted and left as it was, and a second
/// pass finds them all bound.
#[tokio::test]
async fn a_pass_binds_every_value_that_opens_and_a_second_pass_does_nothing() {
    let store = Memory::default();
    for column in COLUMNS {
        for id in 1..=5 {
            let mut stored = row(id, Vec::new());
            let key = if id == 3 { &OTHER } else { &KEY };
            unbound(column, &mut stored, key, "pw");
            store.insert(column, stored);
        }
    }
    let foreign = |column| store.get(column, 3);
    let before: Vec<Stored> = COLUMNS.iter().map(foreign).collect();

    let report = run(&store, &KEY, options(2)).await.unwrap();
    assert_eq!(report.columns.len(), COLUMNS.len());
    for (column, before) in COLUMNS.iter().zip(before) {
        assert_eq!(counts(&report, column), (4, 0, 1, 0), "{}", column.name());
        for id in [1, 2, 4, 5] {
            let now = store.get(column, id);
            assert_eq!(
                opens_bound_as(column, &now, &now.value, now.version),
                b"pw",
                "{}",
                column.name()
            );
        }
        assert_eq!(store.get(column, 3), before, "{}", column.name());
    }
    assert!(report.has_failures());
    let c = &report.columns[0];
    assert_eq!(c.failed_ids, vec![Uuid::from_u128(3)]);

    let again = run(&store, &KEY, options(2)).await.unwrap();
    for column in COLUMNS {
        assert_eq!(counts(&again, column), (0, 4, 1, 0), "{}", column.name());
    }
}

/// Keyset pages: a column of exactly two pages is read in three calls (the
/// last empty), and every row is seen once.
#[tokio::test]
async fn pages_walk_the_key_order_once() {
    let column = column("secrets", "encrypted_value");
    let store = Memory {
        absent: COLUMNS
            .iter()
            .map(|c| c.table)
            .filter(|t| *t != "secrets")
            .collect(),
        ..Memory::default()
    };
    for id in 1..=4 {
        let mut stored = row(id, Vec::new());
        unbound(column, &mut stored, &KEY, "pw");
        store.insert(column, stored);
    }
    let report = run(&store, &KEY, options(2)).await.unwrap();
    assert_eq!(report.columns.len(), 1, "absent tables are skipped");
    assert_eq!(counts(&report, column), (4, 0, 0, 0));
    assert_eq!(*store.pages.lock().unwrap(), 3);
}

/// A row rotated between the read and the write keeps the writer's value.
#[tokio::test]
async fn a_concurrent_write_wins_over_the_reseal() {
    let column = column("oltp_roles", "password_ciphertext");
    let store = Memory {
        rotate_on_swap: [Uuid::from_u128(2)].into(),
        ..Memory::default()
    };
    for id in 1..=2 {
        let mut stored = row(id, Vec::new());
        unbound(column, &mut stored, &KEY, "pw");
        store.insert(column, stored);
    }
    let report = run(&store, &KEY, options(200)).await.unwrap();
    assert_eq!(counts(&report, column), (1, 0, 0, 1));
    assert_eq!(store.get(column, 2).value, b"rotated meanwhile");
}

#[tokio::test]
async fn a_dry_run_counts_and_writes_nothing() {
    let column = column("device_registry", "device_secret");
    let store = Memory::default();
    let mut stored = row(1, Vec::new());
    unbound(column, &mut stored, &KEY, "pw");
    store.insert(column, stored.clone());
    let report = run(
        &store,
        &KEY,
        Options {
            batch_size: 200,
            dry_run: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(counts(&report, column), (1, 0, 0, 0));
    assert_eq!(store.get(column, 1), stored);
    assert!(report.to_string().contains("would re-seal 1"));
}

/// The write matches on the old value and on what the value is bound to; an
/// org secret's also moves `key_version` from 1 to 2.
#[test]
fn the_swap_matches_the_old_value_and_the_binding() {
    let org = column("org_secrets", "ciphertext");
    let mut stored = row(1, Vec::new());
    unbound(org, &mut stored, &KEY, "pw");
    let Decision::Reseal(new) = decide(&KEY, org.framing, &stored).unwrap() else {
        panic!("reseal");
    };
    let (sql, values) = store::swap_statement(org, &stored, &new).unwrap();
    assert_eq!(
        sql,
        "UPDATE org_secrets SET ciphertext = $1, key_version = $6 WHERE id = $2 AND \
         ciphertext = $3 AND org_id = $4 AND name = $5 AND key_version = $7"
    );
    assert_eq!(values.len(), 7);

    let airhouse = column("airhouse_tenants", "bearer_ciphertext");
    let (sql, _) = store::swap_statement(airhouse, &stored, &new).unwrap();
    assert_eq!(
        sql,
        "UPDATE airhouse_tenants SET bearer_ciphertext = $1 WHERE id = $2 AND \
         bearer_ciphertext = $3 AND workspace_id = $4"
    );
    assert!(store::page_sql(airhouse).contains("ORDER BY id LIMIT $2"));
}
