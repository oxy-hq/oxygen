//! Retention of the task history (`agentic_task_transitions`).
//!
//! The rows are written by a trigger on `agentic_task_queue` (runtime
//! migration `AddQueueOperatorTables`), never from here, and go with their
//! task: the foreign key cascades when the queue's own retention deletes a
//! terminal row. That leaves the tasks that never end up terminal for long,
//! and the ones whose class is kept for ever (`OXY_TASK_QUEUE_RETENTION_DAYS=0`),
//! so the sweep here also bounds the table by age.

use std::time::Duration;

use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, Statement};

/// How long a transition is kept when its task outlives it: the longer of the
/// queue's two default windows, so a dead letter still has its history when
/// somebody triages it.
pub const TRANSITION_RETENTION: Duration = Duration::from_secs(30 * 24 * 3600);

/// Rows one sweep deletes at most. The sweep runs hourly; a backlog larger
/// than this drains over the following hours instead of in one long delete
/// against a table every claim writes to.
pub const TRANSITION_PURGE_BATCH: i64 = 50_000;

/// Delete transitions older than `older_than`, oldest first, at most
/// [`TRANSITION_PURGE_BATCH`] of them.
pub async fn purge_old_transitions(
    db: &impl ConnectionTrait,
    older_than: Duration,
) -> Result<u64, DbErr> {
    let res = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "DELETE FROM agentic_task_transitions \
             WHERE id IN ( \
                 SELECT id FROM agentic_task_transitions \
                 WHERE at < now() - make_interval(secs => $1) \
                 ORDER BY at \
                 LIMIT $2 \
             )",
            [
                older_than.as_secs_f64().into(),
                TRANSITION_PURGE_BATCH.into(),
            ],
        ))
        .await?;
    Ok(res.rows_affected())
}
