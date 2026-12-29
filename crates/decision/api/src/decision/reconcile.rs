//! Closing a run its worker lost (review I4). A run's row is closed by the executor's own
//! terminal write; when its queue task (`task_id` is the run id) ended without one — the
//! terminal write failed, the retries ran out on nodes without the decision host, or the
//! reaper dead-lettered a task whose workers kept dying — nothing else would close it.
//!
//! A run is lost when its task ended, or when its task is gone (`purge_old_terminal_tasks`
//! deletes an ended task after its TTL) and it was queued more than
//! [`IN_FLIGHT_MAX_AGE_HOURS`] ago (DE-11). The run row and its task are written in one
//! transaction, so a claimable run with no task is one whose ended task was purged; the
//! grace is a margin, and the same age after which the in-flight cap stops counting a run.
//! A task still `queued` or `claimed` is live however old its run is: a lost claim writes
//! nothing and the queue claims the task again (DE-01).
//!
//! Lost runs are closed when they are read ([`closing_lost`]: `read::load_run`, so the poll
//! route and `ctx.math.run`, and the series and comparison reads), when the in-flight cap
//! counts them ([`super::start`], the runs list), and by the global driver's sweep
//! ([`sweep`]), so a lost run nobody reads is closed too. Each goes through the guarded
//! close, so a run that closed first keeps its status, and several nodes sweeping at once
//! close each run once. The close carries the reason the queue recorded, when it recorded
//! one.

use std::future::Future;

use chrono::{Duration, Utc};
use entity::decision_runs;
use sea_orm::{ConnectionTrait, DbErr, Statement, TransactionTrait};
use uuid::Uuid;

use super::start::IN_FLIGHT_MAX_AGE_HOURS;
use super::store;

/// The error a lost run is closed with.
pub const WORKER_LOST: &str = "the worker lost this run";

/// How many lost runs one sweep closes: a backlog drains over a few passes rather than in
/// one long one.
pub const SWEEP_BATCH: u64 = 500;

/// Claimable runs (of workspace `$1`, among the runs `$2`, each when given) whose task has
/// ended, or is gone and was queued before `$3`, with the reason the queue recorded on the
/// task's `agentic_runs` twin, when it recorded one. `$2` is a Postgres array literal: the
/// workspace's sea-orm carries no array values.
const LOST_RUNS: &str = "SELECT r.run_id, a.error_message FROM decision_runs r \
     LEFT JOIN agentic_task_queue q ON q.task_id = r.run_id::text \
     LEFT JOIN agentic_runs a ON a.id = r.run_id::text \
     WHERE ($1::uuid IS NULL OR r.workspace_id = $1) \
       AND ($2::text IS NULL OR r.run_id = ANY($2::text::uuid[])) \
       AND r.status IN ('queued', 'running') \
       AND (q.queue_status IN ('completed', 'failed', 'cancelled', 'dead') \
            OR (q.task_id IS NULL AND r.queued_at < $3))";

/// Which claimable runs a close looks at.
enum Scope<'a> {
    /// Every run of every workspace: the sweep.
    All,
    /// Every run of one workspace.
    Workspace(Uuid),
    /// These runs of one workspace.
    Runs(Uuid, &'a [Uuid]),
}

/// [`WORKER_LOST`], with the queue's reason after it when there is one.
fn lost_error(reason: Option<String>) -> String {
    match reason.as_deref().map(str::trim) {
        Some(why) if !why.is_empty() => format!("{WORKER_LOST}: {why}"),
        _ => WORKER_LOST.to_string(),
    }
}

/// Close every lost run of `workspace_id` (or only `run_id`) `failed`; how many closed.
pub async fn close_lost(
    db: &(impl ConnectionTrait + TransactionTrait),
    workspace_id: Uuid,
    run_id: Option<Uuid>,
) -> Result<u64, DbErr> {
    match run_id {
        Some(id) => close(db, Scope::Runs(workspace_id, &[id])).await,
        None => close(db, Scope::Workspace(workspace_id)).await,
    }
}

/// Close every lost run of every workspace `failed`, up to [`SWEEP_BATCH`]; how many closed.
pub async fn sweep(db: &(impl ConnectionTrait + TransactionTrait)) -> Result<u64, DbErr> {
    close(db, Scope::All).await
}

/// `runs` of `workspace_id` as a reader may show them: when any is claimable, the lost among
/// them are closed first and `reload` reads them again, so no reader sees a lost run as live.
/// What `read::load_run` and the series and comparison reads go through.
pub async fn closing_lost<F, Fut>(
    db: &(impl ConnectionTrait + TransactionTrait),
    workspace_id: Uuid,
    runs: Vec<decision_runs::Model>,
    reload: F,
) -> Result<Vec<decision_runs::Model>, DbErr>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Vec<decision_runs::Model>, DbErr>>,
{
    let open: Vec<Uuid> = (runs.iter())
        .filter(|r| store::CLAIMABLE.contains(&r.status.as_str()))
        .map(|r| r.run_id)
        .collect();
    if open.is_empty() || close(db, Scope::Runs(workspace_id, &open)).await? == 0 {
        return Ok(runs);
    }
    reload().await
}

async fn close(
    db: &(impl ConnectionTrait + TransactionTrait),
    scope: Scope<'_>,
) -> Result<u64, DbErr> {
    let (workspace_id, runs, sql) = match scope {
        Scope::All => (None, None, format!("{LOST_RUNS} LIMIT {SWEEP_BATCH}")),
        Scope::Workspace(ws) => (Some(ws), None, LOST_RUNS.to_string()),
        Scope::Runs(ws, ids) => (Some(ws), Some(uuid_array(ids)), LOST_RUNS.to_string()),
    };
    let purged_before = Utc::now() - Duration::hours(IN_FLIGHT_MAX_AGE_HOURS);
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            db.get_database_backend(),
            sql,
            [workspace_id.into(), runs.into(), purged_before.into()],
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

/// `ids` as a Postgres array literal, `{a,b}`.
fn uuid_array(ids: &[Uuid]) -> String {
    let ids: Vec<String> = ids.iter().map(Uuid::to_string).collect();
    format!("{{{}}}", ids.join(","))
}

/// One pass of the sweep for the global driver; how many runs it closed. A failed pass is
/// logged and the next one tries again.
pub async fn sweep_tick(db: &(impl ConnectionTrait + TransactionTrait)) -> usize {
    match sweep(db).await {
        Ok(closed) => closed as usize,
        Err(e) => {
            tracing::warn!(error = %e, "decision run: the lost-run sweep failed");
            0
        }
    }
}
