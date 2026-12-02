//! Column-level backlog (ruling B13): org data in a column of a table that is otherwise
//! control plane.
//!
//! A table is placed whole ([`super::TABLES`]); some `Control` tables also carry a column
//! of org-derived numbers that belongs in the org's data plane. Each such column is named
//! here with what it holds and where it belongs, so the admission is as visible as a
//! backlog table. Checked against `information_schema.columns`: a listed column that no
//! migrator creates any more fails, and so does one whose table is not itself placed
//! `Control` (a `Backlog` table moves whole, so its columns need no row).

use std::collections::BTreeSet;

use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};

use super::{Placement, TABLES};
use crate::common::{Schema, fresh_db};

/// One column of a control-plane table that holds org data.
pub struct ColumnBacklog {
    pub table: &'static str,
    pub column: &'static str,
    pub holds: &'static str,
    pub belongs: &'static str,
}

const RA7: &str = "the workspace's Airhouse, with `decision_run_candidates` (ruling R-a7)";

pub const COLUMNS: &[ColumnBacklog] = &[
    ColumnBacklog {
        table: "decision_runs",
        column: "backtest",
        holds: "a backtest's per-entity simulated and actual outputs, their errors and totals",
        belongs: RA7,
    },
    ColumnBacklog {
        table: "decision_runs",
        column: "input_notes",
        holds: "per input, history and observable steps and negative draws read off org series",
        belongs: RA7,
    },
    ColumnBacklog {
        table: "decision_runs",
        column: "sensitivity",
        holds: "optimize's sensitivity: score spread per parameter and edge, per-entity overrides",
        belongs: RA7,
    },
    ColumnBacklog {
        table: "decision_runs",
        column: "entities",
        holds: "the entity keys a run simulated, pinned for its resume and the reach check",
        belongs: RA7,
    },
];

/// What is wrong with `columns` against the placed `tables` and the `live` columns, as
/// `(table, column)`. Empty when nothing is.
pub fn problems(
    columns: &[ColumnBacklog],
    tables: &[(&str, Placement)],
    live: &BTreeSet<(String, String)>,
) -> Vec<String> {
    let placed = |table: &str| tables.iter().find(|(name, _)| *name == table);
    let mut out = Vec::new();
    for c in columns {
        let at = format!("{}.{}", c.table, c.column);
        match placed(c.table) {
            None => out.push(format!("{at}: its table has no placement")),
            Some((_, Placement::Backlog { .. })) => {
                out.push(format!("{at}: its table is Backlog, which moves whole"))
            }
            Some((_, Placement::Control(_))) => {}
        }
        if !live.contains(&(c.table.to_string(), c.column.to_string())) {
            out.push(format!("{at}: no migrator creates this column any more"));
        }
    }
    out
}

async fn live_columns() -> BTreeSet<(String, String)> {
    let (db, _url) = fresh_db(Schema::All).await;
    db.query_all_raw(Statement::from_string(
        DatabaseBackend::Postgres,
        "SELECT table_name, column_name FROM information_schema.columns \
         WHERE table_schema = 'public'",
    ))
    .await
    .expect("list columns")
    .into_iter()
    .map(|row| {
        let table = row.try_get::<String>("", "table_name").expect("table_name");
        let column = row
            .try_get::<String>("", "column_name")
            .expect("column_name");
        (table, column)
    })
    .collect()
}

#[tokio::test]
async fn every_column_placement_names_a_live_column_of_a_control_table() {
    let wrong = problems(COLUMNS, TABLES, &live_columns().await);
    assert!(
        wrong.is_empty(),
        "column placements in tests/platform/data_placement/columns.rs that are wrong: \
         {wrong:?}\n\nA column backlog row names a column that exists, on a table placed \
         Control. A column that left Oxy's database loses its row; a Backlog table moves \
         whole and needs none."
    );
}

#[test]
fn no_column_is_placed_twice_and_each_says_why() {
    let named: BTreeSet<_> = COLUMNS.iter().map(|c| (c.table, c.column)).collect();
    assert_eq!(named.len(), COLUMNS.len(), "a column listed twice");
    for c in COLUMNS {
        assert!(
            !c.holds.trim().is_empty() && !c.belongs.trim().is_empty(),
            "{}.{}: a placement with no reason is an exemption, not a decision",
            c.table,
            c.column
        );
    }
}

fn live(pairs: &[(&str, &str)]) -> BTreeSet<(String, String)> {
    (pairs.iter())
        .map(|(t, c)| (t.to_string(), c.to_string()))
        .collect()
}

fn row(table: &'static str, column: &'static str) -> ColumnBacklog {
    ColumnBacklog {
        table,
        column,
        holds: "numbers",
        belongs: "Airhouse",
    }
}

#[test]
fn a_listed_column_that_no_longer_exists_fails() {
    let tables = [("runs", Placement::Control("lifecycle"))];
    let ok = problems(
        &[row("runs", "result")],
        &tables,
        &live(&[("runs", "result")]),
    );
    assert!(ok.is_empty(), "{ok:?}");
    let gone = problems(&[row("runs", "result")], &tables, &live(&[("runs", "id")]));
    assert_eq!(gone.len(), 1, "a dropped column must fail: {gone:?}");
}

#[test]
fn a_column_whose_table_is_not_placed_control_fails() {
    let live = live(&[("runs", "result"), ("rows", "result")]);
    let unplaced = problems(&[row("runs", "result")], &[], &live);
    assert_eq!(
        unplaced.len(),
        1,
        "an unplaced table must fail: {unplaced:?}"
    );
    let backlog = [(
        "rows",
        Placement::Backlog {
            holds: "numbers",
            belongs: "Airhouse",
        },
    )];
    let whole = problems(&[row("rows", "result")], &backlog, &live);
    assert_eq!(
        whole.len(),
        1,
        "a Backlog table needs no column row: {whole:?}"
    );
}
