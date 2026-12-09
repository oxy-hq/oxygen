//! The Airhouse detail sink over a fake store: the INSERT builder (escaping, chunking), a
//! workspace without Airhouse, and a retried append read back once.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use oxy_decision::DetailRow;
use uuid::Uuid;

use super::super::detail::{DetailFilter, DetailSink, DetailStatus};
use super::super::detail_airhouse::{
    AirhouseDetailSink, DetailStore, MAX_READ_ROWS, NO_AIRHOUSE, StoreError, insert_statements,
    is_missing_table, is_no_tenant, select_sql, store_error,
};

fn row(candidate: usize, entity: &str, t: usize, quantiles: &[(&str, Option<f64>)]) -> DetailRow {
    DetailRow {
        candidate,
        entity: entity.to_string(),
        t,
        field: "state.stock".to_string(),
        quantiles: quantiles
            .iter()
            .map(|(k, v)| (k.to_string(), *v))
            .collect::<BTreeMap<_, _>>(),
    }
}

#[test]
fn insert_sql_escapes_and_chunks() {
    let run = Uuid::nil();
    let at = Utc.with_ymd_and_hms(2026, 11, 9, 1, 2, 3).unwrap();
    let rows = vec![row(
        0,
        "O'Hare; DROP TABLE x;--",
        1,
        &[("p50", Some(1.5)), ("p5", None)],
    )];
    let sql = insert_statements(run, &rows, at, 1000);
    assert_eq!(sql.len(), 1);
    assert!(
        sql[0].starts_with("INSERT INTO oxy_decision.run_detail"),
        "{}",
        sql[0]
    );
    assert!(sql[0].contains("'O''Hare; DROP TABLE x;--'"), "{}", sql[0]);
    assert!(
        sql[0].contains("NULL"),
        "a non-finite quantile is NULL: {}",
        sql[0]
    );
    assert!(sql[0].contains("1.5"));
    assert!(!sql[0].contains('$'), "simple query only");

    // 2 quantiles per row x 1250 rows = 2500 sql rows -> 3 statements of at most 1000.
    let many: Vec<DetailRow> = (0..1250)
        .map(|t| row(0, "a", t, &[("p5", Some(1.0)), ("p50", Some(2.0))]))
        .collect();
    let sql = insert_statements(run, &many, at, 1000);
    assert_eq!(sql.len(), 3);
    let tuples = |s: &str| s.matches("\n(").count();
    assert_eq!(
        sql.iter().map(|s| tuples(s)).collect::<Vec<_>>(),
        [1000, 1000, 500]
    );
}

struct Fake {
    no_airhouse: bool,
    stored: Mutex<Vec<String>>,
    answer: Vec<Vec<Option<String>>>,
}

#[async_trait]
impl DetailStore for Fake {
    async fn ensure(&self, _: Uuid) -> Result<(), StoreError> {
        if self.no_airhouse {
            Err(StoreError::NoAirhouse)
        } else {
            Ok(())
        }
    }
    async fn exec(&self, _: Uuid, sql: &str) -> Result<(), StoreError> {
        self.stored.lock().unwrap().push(sql.to_string());
        Ok(())
    }
    async fn query(&self, _: Uuid, _: &str) -> Result<Vec<Vec<Option<String>>>, StoreError> {
        Ok(self.answer.clone())
    }
}

fn fake(no_airhouse: bool, answer: Vec<Vec<Option<String>>>) -> Arc<Fake> {
    Arc::new(Fake {
        no_airhouse,
        stored: Mutex::new(vec![]),
        answer,
    })
}

#[tokio::test]
async fn no_airhouse_marks_detail_unavailable() {
    let store = fake(true, vec![]);
    let sink = AirhouseDetailSink::new(store.clone());
    let rows = vec![row(0, "a", 0, &[("p50", Some(1.0))])];
    let status = sink.write(Uuid::nil(), Uuid::nil(), &rows).await.unwrap();
    assert_eq!(status, DetailStatus::Unavailable("no Airhouse".into()));
    assert_eq!(status.as_column(), "unavailable: no Airhouse");
    assert!(store.stored.lock().unwrap().is_empty());
}

#[tokio::test]
async fn write_reports_the_rows_it_wrote() {
    let store = fake(false, vec![]);
    let sink = AirhouseDetailSink::new(store.clone());
    let rows = vec![row(0, "a", 0, &[("p5", Some(1.0)), ("p50", Some(2.0))])];
    let status = sink.write(Uuid::nil(), Uuid::nil(), &rows).await.unwrap();
    assert_eq!(status, DetailStatus::Written { rows: 1 });
    assert_eq!(store.stored.lock().unwrap().len(), 1);
}

fn cells(c: &str, e: &str, t: &str, q: &str, v: &str) -> Vec<Option<String>> {
    [c, e, t, "state.stock", q, v]
        .iter()
        .map(|s| Some(s.to_string()))
        .collect()
}

#[tokio::test]
async fn read_dedupes_retried_append() {
    // A re-claimed task appended the same run's detail twice.
    let once = [
        cells("0", "a", "0", "p5", "1"),
        cells("0", "a", "0", "p50", "2"),
        cells("1", "a", "0", "p50", "7"),
    ];
    let answer: Vec<_> = once.iter().chain(once.iter()).cloned().collect();
    let sink = AirhouseDetailSink::new(fake(false, answer));
    let filter = DetailFilter {
        limit: 100,
        ..Default::default()
    };
    let rows = sink.read(Uuid::nil(), Uuid::nil(), filter).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].candidate, 0);
    assert_eq!(rows[0].quantiles["p5"], Some(1.0));
    assert_eq!(rows[0].quantiles["p50"], Some(2.0));
    assert_eq!(rows[1].candidate, 1);
}

fn limit_of(sql: &str) -> u32 {
    let after = sql.split("LIMIT ").nth(1).expect("a LIMIT");
    after
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn select_limit_leaves_room_to_flag_truncation() {
    let ask = |limit| {
        select_sql(
            Uuid::nil(),
            &DetailFilter {
                limit,
                ..Default::default()
            },
        )
    };
    assert_eq!(limit_of(&ask(MAX_READ_ROWS + 1)), MAX_READ_ROWS + 1);
    assert_eq!(limit_of(&ask(50_000)), MAX_READ_ROWS + 1);
    assert_eq!(limit_of(&ask(7)), 7);
    // 0 is "the default cap", not one row.
    assert_eq!(limit_of(&ask(0)), MAX_READ_ROWS);
}

#[test]
fn select_sql_dedupes_before_limiting_and_escapes_filters() {
    let filter = DetailFilter {
        candidate: Some(2),
        entity: Some("it's".into()),
        field: Some("state.x".into()),
        within: None,
        limit: 5,
    };
    let sql = select_sql(Uuid::nil(), &filter);
    assert!(sql.contains(
        "PARTITION BY run_id, candidate, entity, t, field, quantile ORDER BY recorded_at DESC"
    ));
    assert!(
        sql.contains("candidate = 2 AND entity = 'it''s' AND field = 'state.x'"),
        "{sql}"
    );
    let (dedupe, rest) = sql.split_once("k AS (").unwrap();
    assert!(!dedupe.contains("LIMIT"));
    let (k, outer) = rest.split_once(") SELECT").unwrap();
    assert!(k.contains("WHERE rn = 1") && k.contains("LIMIT 5"), "{k}");
    assert!(outer.contains("d.rn = 1") && !outer.contains("LIMIT"));
}

#[test]
fn only_a_missing_tenant_is_no_airhouse() {
    use airhouse::tenant::AirhouseError;
    let missing = "airhouse tenant for workspace 0000 not found";
    assert!(is_no_tenant(&AirhouseError::Disabled));
    assert!(is_no_tenant(&AirhouseError::Mint(missing.into())));
    assert!(!is_no_tenant(&AirhouseError::Mint(
        "airhouse error: not found: /tenants/x".into()
    )));
    assert!(!is_no_tenant(&AirhouseError::Connect("not found".into())));
}

#[test]
fn a_missing_schema_or_table_reads_as_empty() {
    assert!(is_missing_table(
        "Catalog Error: Table with name run_detail does not exist!"
    ));
    assert!(is_missing_table(
        "Catalog Error: Schema with name oxy_decision does not exist!"
    ));
    assert!(!is_missing_table(
        "Catalog Error: Table with name other does not exist!"
    ));
}

#[test]
fn doubles_are_written_compactly() {
    let at = Utc.with_ymd_and_hms(2026, 11, 9, 1, 2, 3).unwrap();
    let rows = vec![row(
        0,
        "a",
        0,
        &[("p1", Some(1e300)), ("p2", Some(1e-300)), ("p3", Some(1.5))],
    )];
    let sql = &insert_statements(Uuid::nil(), &rows, at, 1000)[0];
    assert!(sql.len() < 600, "{} bytes", sql.len());
    assert!(
        sql.contains("1e300") && sql.contains("1e-300") && sql.contains("1.5e0"),
        "{sql}"
    );
}

/// A store in a process with Airhouse turned off (`AirhouseError::Disabled`).
struct Disabled;

#[async_trait]
impl DetailStore for Disabled {
    async fn ensure(&self, _: Uuid) -> Result<(), StoreError> {
        Err(StoreError::Disabled)
    }
    async fn exec(&self, _: Uuid, _: &str) -> Result<(), StoreError> {
        Err(StoreError::Disabled)
    }
    async fn query(&self, _: Uuid, _: &str) -> Result<Vec<Vec<Option<String>>>, StoreError> {
        Err(StoreError::Disabled)
    }
}

#[test]
fn airhouse_off_in_this_process_is_not_a_workspace_without_one() {
    use airhouse::tenant::AirhouseError;
    let missing = "airhouse tenant for workspace 0000 not found";
    assert!(matches!(
        store_error(AirhouseError::Disabled),
        StoreError::Disabled
    ));
    assert!(matches!(
        store_error(AirhouseError::Mint(missing.into())),
        StoreError::NoAirhouse
    ));
}

/// Review F2: with Airhouse off here a write and a read still say "no Airhouse", but a
/// delete fails, so retention marks nothing it did not delete; a process with Airhouse
/// configured prunes it later.
#[tokio::test]
async fn airhouse_off_in_this_process_fails_a_delete() {
    let sink = AirhouseDetailSink::new(Arc::new(Disabled));
    let rows = vec![row(0, "a", 0, &[("p50", Some(1.0))])];

    let status = sink.write(Uuid::nil(), Uuid::nil(), &rows).await.unwrap();
    assert_eq!(status, DetailStatus::Unavailable(NO_AIRHOUSE.into()));
    let read = sink
        .read(Uuid::nil(), Uuid::nil(), DetailFilter::default())
        .await;
    assert_eq!(read.unwrap_err(), NO_AIRHOUSE);

    let deleted = sink.delete(Uuid::nil(), &[Uuid::new_v4()]).await;
    assert_ne!(deleted.unwrap_err(), NO_AIRHOUSE);
}
