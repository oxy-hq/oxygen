//! The columns each side's SQL reads of the other's tables still exist
//! (domain AC1b, decision (b), both directions).
//!
//! Every write to the run record goes through `RunLedger`, and every write to
//! the queue stays the orchestrator's. Read-only SQL may still join across the
//! line, in both directions:
//!
//! - **the orchestrator reads the run record**: the recovery selections and
//!   the release of roots (`oxy-airconductor`'s `crud/{recovery, queue}`), with the
//!   kernel predicate `customer_run_sql` (`metadata`) they embed;
//! - **the runtime reads the queue**: the guarded run writes, which re-check
//!   that nothing in the run's queue tree is live in the same statement
//!   (`lifecycle/crud/{guarded, boot_cleanup}`), and the queue reads the
//!   transport serves (`queue_reads`: the run tree's outcomes, the airway
//!   cancel's queue status, the workspace queue health, AC1f-5).
//!
//! When the orchestrator leaves for its own crates (AC1), a rename or drop on
//! one side would compile on both and fail only when the statement runs. This
//! test makes that drift fail the build: it lists every column each side names
//! of the other's tables and checks each against the migrated schema.
//!
//! Renaming or dropping one of these columns needs the other side's SQL changed
//! in the same PR. A column either side starts to read needs its line here.
//!
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(orchestrator_run_columns_test)'

use std::collections::BTreeSet;

use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};

use crate::queue_support::test_db;

/// `(table, column)` for every run-record column the orchestrator's SQL names.
const ORCHESTRATOR_READS: &[(&str, &str)] = &[
    ("agentic_runs", "id"),
    ("agentic_runs", "parent_run_id"),
    ("agentic_runs", "task_status"),
    ("agentic_runs", "metadata"),
    ("agentic_runs", "source_type"),
    ("agentic_runs", "workspace_id"),
    ("agentic_runs", "driver_id"),
    ("agentic_runs", "driver_heartbeat_at"),
    ("agentic_runs", "updated_at"),
];

/// `(table, column)` for every queue column the runtime's SQL names.
const RUNTIME_READS: &[(&str, &str)] = &[
    ("agentic_task_queue", "task_id"),
    ("agentic_task_queue", "root_task_id"),
    ("agentic_task_queue", "queue_status"),
    // `queue_reads::get_queue_stats`: the join, the stale filter and
    // `QueueTaskRow`'s columns.
    ("agentic_task_queue", "run_id"),
    ("agentic_task_queue", "worker_id"),
    ("agentic_task_queue", "claim_count"),
    ("agentic_task_queue", "max_claims"),
    ("agentic_task_queue", "last_heartbeat"),
    ("agentic_task_queue", "visibility_timeout_secs"),
    ("agentic_task_queue", "created_at"),
    ("agentic_task_queue", "updated_at"),
    // `queue_reads::outcome_statuses_for_parent`.
    ("agentic_task_outcomes", "child_id"),
    ("agentic_task_outcomes", "parent_id"),
    ("agentic_task_outcomes", "status"),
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

/// The columns of `reads` the migrated schema lacks, as `table.column`.
async fn missing(db: &sea_orm::DatabaseConnection, reads: &[(&str, &str)]) -> Vec<String> {
    let mut missing = Vec::new();
    let tables: BTreeSet<&str> = reads.iter().map(|(t, _)| *t).collect();
    for table in tables {
        let have = columns_of(db, table).await;
        assert!(!have.is_empty(), "table {table} not found after migrations");
        for (t, column) in reads.iter().filter(|(t, _)| *t == table) {
            if !have.contains(*column) {
                missing.push(format!("{t}.{column}"));
            }
        }
    }
    missing
}

#[tokio::test(flavor = "multi_thread")]
async fn every_run_column_the_orchestrator_reads_exists() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let missing = missing(&db, ORCHESTRATOR_READS).await;
    assert!(
        missing.is_empty(),
        "the orchestrator's SQL reads run-record columns the migrations no longer have: {missing:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn every_queue_column_the_runtime_reads_exists() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let missing = missing(&db, RUNTIME_READS).await;
    assert!(
        missing.is_empty(),
        "the runtime's SQL reads queue columns the migrations no longer have: {missing:?}"
    );
}
