//! The queue reads `agentic-http` serves, as plain SQL on the queue tables.
//!
//! The orchestrator owns `agentic_task_queue` and `agentic_task_outcomes`, and
//! leaves this crate for Airconductor (AC1). The transport may name only this
//! crate, so the three reads its routes make of those tables live here, outside
//! `orchestrator/`, and stay with the runtime after the lift (AC1f-5, user
//! decision 2026-12-10, replacing "the reads move to `oxy-api-admin`"):
//!
//! - [`outcome_statuses_for_parent`]: the run tree's per-child outcome
//!   (`GET /coordinator/runs/{id}/tree`);
//! - [`queue_status`]: the airway cancel's "may a driver hold this run?" check;
//! - [`get_queue_stats`]: the workspace queue health (`GET /coordinator/queue`).
//!
//! Read-only SQL across the line is a schema contract (crate-tiers.md,
//! Airconductor decision 5): every queue column named here is listed in
//! `tests/integration/orchestrator_run_columns_test.rs`, which fails the build
//! when one is renamed or dropped. Writes to these tables stay the
//! orchestrator's.

mod stats;

pub use stats::{DEAD_TASKS_LIMIT, QueueStats, QueueTaskRow, STALE_TASKS_LIMIT, get_queue_stats};

use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, FromQueryResult, Statement};

/// One child's recorded outcome: its task id and `done` | `failed` |
/// `cancelled`. The two columns of `agentic_task_outcomes` the run tree shows.
#[derive(Debug, Clone, PartialEq, Eq, FromQueryResult)]
pub struct ChildOutcomeStatus {
    pub child_id: String,
    pub status: String,
}

/// Every recorded child outcome under `parent_id`, in no particular order
/// (`child_id` is the table's key, so a child appears at most once).
pub async fn outcome_statuses_for_parent<C: ConnectionTrait>(
    db: &C,
    parent_id: &str,
) -> Result<Vec<ChildOutcomeStatus>, DbErr> {
    ChildOutcomeStatus::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT child_id, status FROM agentic_task_outcomes WHERE parent_id = $1",
        [parent_id.into()],
    ))
    .all(db)
    .await
}

/// The `queue_status` of the task keyed `task_id`, or `None` when the queue
/// holds no such row. A root run's task id is its run id.
pub async fn queue_status<C: ConnectionTrait>(
    db: &C,
    task_id: &str,
) -> Result<Option<String>, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        queue_status: String,
    }
    Ok(Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT queue_status FROM agentic_task_queue WHERE task_id = $1",
        [task_id.into()],
    ))
    .one(db)
    .await?
    .map(|r| r.queue_status))
}
