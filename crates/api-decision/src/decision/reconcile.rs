//! Closing a run its worker lost (review I4). A run's row is closed by the executor's own
//! terminal write; when its queue task (`task_id` is the run id) ended without one — the
//! terminal write failed, the retries ran out on nodes without the decision host, or the
//! reaper dead-lettered a task whose workers kept dying — nothing else would close it.
//!
//! No sweep: the run is closed when it is read ([`super::read::load_run`], so the poll route
//! and `ctx.math.run`) and when the in-flight cap counts it ([`super::start`]), through the
//! guarded close, so a run that closed first keeps its status. The close carries the reason
//! the queue recorded, when it recorded one. It needs the task's queue row, which
//! `purge_old_terminal_tasks` deletes after its TTL: a lost run nobody reads before then
//! stays open.

use sea_orm::{ConnectionTrait, DbErr, Statement};
use uuid::Uuid;

use super::store;

/// The error a lost run is closed with.
pub const WORKER_LOST: &str = "the worker lost this run";

/// Claimable runs of `workspace_id` (only `run_id`, when given) whose task has ended, with
/// the reason the queue recorded on the task's `agentic_runs` twin, when it recorded one.
const LOST_RUNS: &str = "SELECT r.run_id, a.error_message FROM decision_runs r \
     JOIN agentic_task_queue q ON q.task_id = r.run_id::text \
     LEFT JOIN agentic_runs a ON a.id = r.run_id::text \
     WHERE r.workspace_id = $1 AND ($2::uuid IS NULL OR r.run_id = $2) \
       AND r.status IN ('queued', 'running') \
       AND q.queue_status IN ('completed', 'failed', 'cancelled', 'dead')";

/// [`WORKER_LOST`], with the queue's reason after it when there is one.
fn lost_error(reason: Option<String>) -> String {
    match reason.as_deref().map(str::trim) {
        Some(why) if !why.is_empty() => format!("{WORKER_LOST}: {why}"),
        _ => WORKER_LOST.to_string(),
    }
}

/// Close every lost run of `workspace_id` (or only `run_id`) `failed`; how many closed.
pub async fn close_lost(
    db: &impl ConnectionTrait,
    workspace_id: Uuid,
    run_id: Option<Uuid>,
) -> Result<u64, DbErr> {
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            db.get_database_backend(),
            LOST_RUNS,
            [workspace_id.into(), run_id.into()],
        ))
        .await?;
    let mut closed = 0;
    for row in rows {
        let lost: Uuid = row.try_get("", "run_id")?;
        let reason: Option<String> = row.try_get("", "error_message")?;
        if store::fail_run(db, lost, lost_error(reason)).await? {
            tracing::warn!(run_id = %lost, "decision run: its task ended without a terminal write; closed failed");
            closed += 1;
        }
    }
    Ok(closed)
}
