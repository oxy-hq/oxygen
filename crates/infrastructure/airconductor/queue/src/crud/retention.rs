//! Retention: delete terminal queue rows past their window, in batches.

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement};

/// Delete terminal task-queue rows older than their retention window, so the
/// queue doesn't grow unbounded with the history of every job ever run.
///
/// Two windows on purpose: `completed_ttl` covers the bulk happy-path rows
/// (`completed`, `cancelled`), `dead_ttl` covers `failed`/`dead` rows which
/// stay longer because they're the dead-letter triage surface. A `None` window
/// disables pruning for that class (keep forever). Only ever touches TERMINAL
/// rows — never `queued`/`claimed` — so an in-flight task can't be deleted out
/// from under a worker. FK-safe: `agentic_task_outcomes` references
/// `agentic_runs`, not this table.
pub async fn purge_old_terminal_tasks(
    db: &DatabaseConnection,
    completed_ttl: Option<std::time::Duration>,
    dead_ttl: Option<std::time::Duration>,
) -> Result<u64, DbErr> {
    let limits = PurgeLimits::default();
    let mut total = 0u64;
    if let Some(ttl) = completed_ttl {
        total += purge_terminal_class(db, PURGE_COMPLETED_SQL, ttl, limits).await?;
    }
    if let Some(ttl) = dead_ttl {
        total += purge_terminal_class(db, PURGE_DEAD_SQL, ttl, limits).await?;
    }
    Ok(total)
}

/// How much one retention pass may delete: `batch` rows a statement, `max_batches`
/// statements a class.
///
/// One `DELETE` of everything past the window was a single statement whose length grew
/// with the backlog: a week of rows after an outage of the prune, on the table every
/// claim writes to, and the first thing a statement timeout would cancel. In batches each
/// statement is short, its locks are released between them, and a pass that cannot finish
/// leaves the rest for the next hour.
#[derive(Debug, Clone, Copy)]
pub struct PurgeLimits {
    pub batch: i64,
    pub max_batches: u32,
}

impl Default for PurgeLimits {
    /// A million rows a class an hour, per process: far above what the queue ends in an
    /// hour, so only a backlog ever meets the cap.
    fn default() -> Self {
        Self {
            batch: 5_000,
            max_batches: 200,
        }
    }
}

/// The statuses are literals, not a parameter: `idx_task_queue_terminal_updated` is
/// partial on the terminal statuses and serves a query only when the planner can prove
/// the query implies that predicate. `SKIP LOCKED` lets the several processes that prune
/// each hour take different rows instead of queueing behind each other.
const PURGE_COMPLETED_SQL: &str = "DELETE FROM agentic_task_queue \
     WHERE task_id IN ( \
         SELECT task_id FROM agentic_task_queue \
         WHERE queue_status IN ('completed', 'cancelled') \
           AND updated_at < now() - ($1 * interval '1 second') \
         ORDER BY updated_at \
         LIMIT $2 \
         FOR UPDATE SKIP LOCKED \
     )";

const PURGE_DEAD_SQL: &str = "DELETE FROM agentic_task_queue \
     WHERE task_id IN ( \
         SELECT task_id FROM agentic_task_queue \
         WHERE queue_status IN ('failed', 'dead') \
           AND updated_at < now() - ($1 * interval '1 second') \
         ORDER BY updated_at \
         LIMIT $2 \
         FOR UPDATE SKIP LOCKED \
     )";

/// Delete one class of terminal rows past `ttl`, oldest first, in batches. Stops at the
/// first short batch (nothing more is past the window) or at `limits.max_batches`.
async fn purge_terminal_class(
    db: &DatabaseConnection,
    sql: &'static str,
    ttl: std::time::Duration,
    limits: PurgeLimits,
) -> Result<u64, DbErr> {
    let secs = ttl.as_secs() as i64;
    let mut total = 0u64;
    for _ in 0..limits.max_batches {
        let deleted = db
            .execute_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                sql,
                [secs.into(), limits.batch.into()],
            ))
            .await?
            .rows_affected();
        total += deleted;
        if deleted < limits.batch as u64 {
            break;
        }
    }
    Ok(total)
}

/// [`purge_old_terminal_tasks`] for the `completed` / `cancelled` class with the limits
/// given, so a test can prove the batching without a million rows.
pub async fn purge_completed_tasks_with_limits(
    db: &DatabaseConnection,
    ttl: std::time::Duration,
    limits: PurgeLimits,
) -> Result<u64, DbErr> {
    purge_terminal_class(db, PURGE_COMPLETED_SQL, ttl, limits).await
}
