//! Run-record writes guarded by the run's queue tree: each re-checks, in the
//! same statement as its write, that nothing in the tree is still `queued` or
//! `claimed` (domain AC1b).
//!
//! They write `agentic_runs`, which only agentic-runtime writes, so they live
//! with the record; moved here from `orchestrator::crud::{dead_letter,
//! recovery}`. The guard reads `agentic_task_queue`, the orchestrator's table,
//! and the both-ways schema guard
//! (`tests/integration/orchestrator_run_columns_test.rs`) pins the columns it
//! reads. The orchestrator reaches [`fail_unheld_tree`] through the
//! `RunLedger` port; `complete_run_with_lost_outcome` is the airway
//! recovery's, which names it directly.

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement};

use super::DRIVER_LEASE_TTL_SECS;

/// Fail root run `root_run_id` and its non-terminal descendants with `error`,
/// **unless something still holds it**: a fresh driver lease, or a live entry
/// anywhere in its queue tree. `true` when the root was failed; its streams
/// are then woken, best-effort, since the row is committed either way.
pub async fn fail_unheld_tree(
    db: &DatabaseConnection,
    root_run_id: &str,
    error: &str,
) -> Result<bool, DbErr> {
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            FAIL_UNHELD_TREE,
            [
                root_run_id.into(),
                error.into(),
                (DRIVER_LEASE_TTL_SECS as i32).into(),
            ],
        ))
        .await?;
    let root_failed = rows.iter().any(|r| {
        r.try_get::<String>("", "id")
            .is_ok_and(|id| id == root_run_id)
    });
    if root_failed {
        // Row-only terminal transition: wake the run's streams to it.
        super::notify_run_events_best_effort(db, root_run_id).await;
    }
    Ok(root_failed)
}

/// `$1` root run id, `$2` error, `$3` lease TTL. The `root` CTE is the whole
/// guard — not terminal, no fresh lease, no live entry in the tree — and is
/// locked so a driver taking the lease meanwhile waits for this write and
/// then sees a terminal run. The queue side keys on `root_task_id`; the run
/// side is `retire_run`'s `LIKE` (`agentic_runs` has no root column).
const FAIL_UNHELD_TREE: &str = "\
    WITH root AS ( \
        SELECT id FROM agentic_runs \
         WHERE id = $1 \
           AND (task_status IS NULL \
                OR task_status NOT IN ('done', 'failed', 'cancelled', 'timed_out')) \
           AND (driver_id IS NULL OR driver_heartbeat_at IS NULL \
                OR driver_heartbeat_at < now() - make_interval(secs => $3)) \
           AND NOT EXISTS ( \
               SELECT 1 FROM agentic_task_queue q \
                WHERE q.root_task_id = $1 \
                  AND q.queue_status IN ('queued', 'claimed')) \
         FOR UPDATE) \
    UPDATE agentic_runs r \
       SET task_status = 'failed', error_message = $2, \
           driver_id = NULL, driver_heartbeat_at = NULL, updated_at = now() \
      FROM root \
     WHERE (r.id = root.id OR r.id LIKE root.id || '.%') \
       AND (r.task_status IS NULL \
            OR r.task_status NOT IN ('done', 'failed', 'cancelled', 'timed_out')) \
    RETURNING r.id";

/// Finish a root run whose work completed but whose `Done` outcome was lost.
/// Returns whether the run was changed.
///
/// The window this closes: `DurableTransport` stamps the task's queue row
/// `completed` and only then hands the outcome to the in-process coordinator,
/// which is what writes `task_status = done`. A process that dies between the
/// two leaves a finished run non-terminal with nothing to resume, and recovery
/// used to retire it as `failed` — a visible boundary over a run whose work had
/// finished.
///
/// Domain-agnostic on purpose: deciding that the work *did* finish needs the
/// domain's own terminal events, so that is the caller's job (for airway,
/// `agentic_pipeline::airway_recovery`). This only writes the result, with the
/// same `metadata` the coordinator's `update_run_done` would have written.
///
/// **Refuses — returns `false` and writes nothing — while any task in the run's
/// tree is still `queued` or `claimed`.** Live work means the evidence the
/// caller read may describe an earlier attempt (a reset-in-place retry whose
/// event delete failed, say), and finishing the run would drop that work. The
/// check sits in the same statement as the write, so a row queued in between
/// cannot slip past it; and since nothing live is ever cancelled here, the run
/// row and its queue rows cannot end up disagreeing, which is the asymmetry
/// `retire_run` documents. Also `false` for a run that is already terminal.
pub async fn complete_run_with_lost_outcome(
    db: &DatabaseConnection,
    run_id: &str,
    metadata: Option<serde_json::Value>,
) -> Result<bool, DbErr> {
    // `COALESCE($2, task_metadata)`: `None` keeps what is there, matching
    // `transition_run`'s "None means leave unchanged". `answer = ''` matches
    // what a root `Done` with an empty answer writes (airway's always is). The
    // tree predicate is `cancel_queued_tasks_for_run`'s.
    let res = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE agentic_runs \
                SET task_status = 'done', answer = COALESCE(answer, ''), \
                    task_metadata = COALESCE($2, task_metadata), error_message = NULL, \
                    driver_id = NULL, driver_heartbeat_at = NULL, updated_at = now() \
              WHERE id = $1 \
                AND (task_status IS NULL \
                     OR task_status NOT IN ('done', 'failed', 'cancelled', 'timed_out')) \
                AND NOT EXISTS ( \
                    SELECT 1 FROM agentic_task_queue q \
                     WHERE q.root_task_id = $1 \
                       AND q.queue_status IN ('queued', 'claimed'))",
            [run_id.into(), metadata.into()],
        ))
        .await?;
    let changed = res.rows_affected() > 0;
    if changed {
        // Row-only terminal transition: wake the run's streams to it.
        // Best-effort: the row is committed, and the caller's lease release
        // must not hinge on a second acquire.
        super::notify_run_events_best_effort(db, run_id).await;
    }
    Ok(changed)
}
