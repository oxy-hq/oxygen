//! The run-record columns the orchestrator's own SQL reads still exist
//! (domain AC1b, decision (b)).
//!
//! Every write to the run record goes through `RunLedger`. Read-only joins
//! against `agentic_runs` may stay as SQL in the orchestrator, so that SQL
//! names run-record columns that agentic-runtime's migrations own. When the
//! orchestrator leaves for its own crate (AC1), a rename or drop on the runtime
//! side would compile on both sides and fail only when the statement runs. This
//! test makes that drift fail the build instead: it lists every run-record
//! column the orchestrator's SQL names (in `orchestrator/crud/{recovery,
//! queue, queue_stats, boot_cleanup, dead_letter}`, and the kernel predicates
//! it embeds: `customer_run_sql` reads `metadata` and `source_type`), and
//! checks each against the migrated schema.
//!
//! Renaming or dropping one of these columns needs the orchestrator's SQL
//! changed in the same PR. Adding a column the orchestrator starts to read
//! needs its line here.
//!
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(orchestrator_run_columns_test)'

use std::collections::BTreeSet;

use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};

use super::eviction_safety_test::test_db;

/// `(table, column)` for every run-record column the orchestrator's SQL names.
const ORCHESTRATOR_READS: &[(&str, &str)] = &[
    ("agentic_runs", "id"),
    ("agentic_runs", "parent_run_id"),
    ("agentic_runs", "task_status"),
    ("agentic_runs", "task_metadata"),
    ("agentic_runs", "answer"),
    ("agentic_runs", "error_message"),
    ("agentic_runs", "metadata"),
    ("agentic_runs", "source_type"),
    ("agentic_runs", "workspace_id"),
    ("agentic_runs", "driver_id"),
    ("agentic_runs", "driver_heartbeat_at"),
    ("agentic_runs", "updated_at"),
    ("agentic_run_events", "run_id"),
];

async fn columns_of(db: &sea_orm::DatabaseConnection, table: &str) -> BTreeSet<String> {
    db.query_all_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT column_name::text AS column_name FROM information_schema.columns \
          WHERE table_schema = current_schema() AND table_name = $1",
        [table.into()],
    ))
    .await
    .expect("read information_schema")
    .into_iter()
    .map(|row| {
        row.try_get::<String>("", "column_name")
            .expect("column_name")
    })
    .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_run_column_the_orchestrator_reads_exists() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let mut missing = Vec::new();
    for table in ["agentic_runs", "agentic_run_events"] {
        let have = columns_of(&db, table).await;
        assert!(!have.is_empty(), "table {table} not found after migrations");
        for (t, column) in ORCHESTRATOR_READS.iter().filter(|(t, _)| *t == table) {
            if !have.contains(*column) {
                missing.push(format!("{t}.{column}"));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "the orchestrator's SQL reads run-record columns the migrations no longer have: {missing:?}"
    );
}
