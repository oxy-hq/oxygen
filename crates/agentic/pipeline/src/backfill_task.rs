//! A chunked airway backfill as a queued task:
//! `TaskSpec::Custom { kind: "airway_backfill_range", payload }`.
//!
//! `POST /agentic-airway/chunked-backfill` and `/resume-backfill` used to drive
//! the range in a detached task in the process that accepted the request. That
//! pinned both routes to the Factory (`OXY_ROLE=ide`): a `serve` replica runs
//! no workers, and a drive there would die with the pod. Now the request
//! records the range (or reads its coverage) and enqueues this task at
//! [`TaskScope::Global`](agentic_core::airconductor::TaskScope::Global); the worker fleet claims it,
//! rebuilds the workspace's `PlatformContext` from the run's `workspace_id`,
//! and drives the range there.
//!
//! **Re-running is safe.** A worker that dies mid-drive leaves its task to be
//! reclaimed, and the second drive runs the same range again: every chunk
//! checkpoint that reached `done` is skipped (`run_one_chunk`), so only the
//! unfinished periods run. That is also why the task carries no retry policy —
//! a chunk's failure is recorded on its checkpoint and a person resumes it,
//! exactly as before.
//!
//! **Rollout.** A worker one release behind has no handler for this kind and
//! fails the task with "no registered executor"; the range stays resumable, and
//! a Resume once the fleet has rolled drives it.

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::TaskOutcome;
use sea_orm::DatabaseConnection;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::backfill::{BackfillSummary, drive_backfill_range, resume_backfill_range};

/// The task and its kind: `agentic-runtime`'s (by way of `agentic-ports`, depth agentic-4) (B1). They
/// name no airway table. The kind stays re-exported at its old path, which
/// `oxy-server`'s drive policy names.
pub use agentic_runtime::airway::backfill::AIRWAY_BACKFILL_RANGE_KIND;
use agentic_runtime::airway::backfill::BackfillRangeTask;

/// The worker side: drive the range on `platform` (the run's workspace) and
/// end the run with the tally, or with the reason the drive could not start.
/// [`execute_backfill_range`] on `exec`'s platform, its chunk runs reporting to
/// the observers of `exec`'s runtime state. An executor with no runtime state
/// (a bare host-operation one) refuses the range rather than drive runs whose
/// failures nobody would be told of.
pub(crate) fn execute_for(
    exec: &crate::executor::PipelineTaskExecutor,
    payload: &serde_json::Value,
) -> Result<ExecutingTask, String> {
    let state = exec.state.as_ref().ok_or_else(|| {
        format!(
            "{AIRWAY_BACKFILL_RANGE_KIND}: this executor holds no runtime state, so its \
             runs' observers are unknown; refusing to drive the range"
        )
    })?;
    let host = crate::backfill_host::BackfillHost {
        platform: exec.platform.clone(),
        observers: state.observers.clone(),
    };
    execute_backfill_range(exec.db.clone(), host, payload)
}

pub(crate) fn execute_backfill_range(
    db: DatabaseConnection,
    host: crate::backfill_host::BackfillHost,
    payload: &serde_json::Value,
) -> Result<ExecutingTask, String> {
    let task: BackfillRangeTask = serde_json::from_value(payload.clone())
        .map_err(|e| format!("bad {AIRWAY_BACKFILL_RANGE_KIND} payload: {e}"))?;
    let (event_tx, events) = mpsc::channel(4);
    let (outcome_tx, outcomes) = mpsc::channel(1);
    agentic_runtime::hub_task::spawn_with_hub(async move {
        let _ = event_tx
            .send((
                "airway_backfill_range_started".into(),
                serde_json::json!({ "range_id": task.range_id, "resume": task.resume }),
            ))
            .await;
        let _ = outcome_tx.send(drive(&db, host, task).await).await;
    });
    Ok(ExecutingTask {
        events,
        outcomes,
        cancel: CancellationToken::new(),
        answers: None,
    })
}

async fn drive(
    db: &DatabaseConnection,
    host: crate::backfill_host::BackfillHost,
    task: BackfillRangeTask,
) -> TaskOutcome {
    let result = if task.resume {
        resume_backfill_range(db, host, task.range_id, None, |_| {}).await
    } else {
        drive_backfill_range(db, host, task.range_id, None, |_| {}).await
    };
    match result {
        Ok(summary) => TaskOutcome::Done {
            answer: tally(&summary),
            metadata: Some(serde_json::json!({
                "range_id": task.range_id,
                "total": summary.total,
                "done": summary.done,
                "failed": summary.failed,
                "deferred": summary.deferred,
            })),
        },
        Err(e) => {
            tracing::error!(%e, range_id = %task.range_id, "airway backfill range drive failed");
            TaskOutcome::Failed(format!("backfill range {}: {e}", task.range_id))
        }
    }
}

/// The run's answer: what the drive did, in the coverage view's words.
fn tally(s: &BackfillSummary) -> String {
    format!(
        "{} of {} chunks done ({} resumed, {} degraded, {} failed, {} deferred)",
        s.done, s.total, s.resumed, s.degraded, s.failed, s.deferred
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn the_payload_round_trips_and_names_its_fields() {
        let task = BackfillRangeTask {
            range_id: Uuid::nil(),
            resume: true,
        };
        let value = serde_json::to_value(task).unwrap();
        assert_eq!(
            value,
            serde_json::json!({ "range_id": Uuid::nil(), "resume": true })
        );
        assert_eq!(
            serde_json::from_value::<BackfillRangeTask>(value).unwrap(),
            task
        );
    }

    #[test]
    fn a_payload_without_its_range_is_refused() {
        let decoded: Result<BackfillRangeTask, _> =
            serde_json::from_value(serde_json::json!({ "resume": false }));
        assert!(decoded.is_err());
    }

    #[test]
    fn the_tally_reads_like_the_coverage_view() {
        let s = BackfillSummary {
            total: 12,
            done: 10,
            resumed: 1,
            degraded: 0,
            failed: 1,
            deferred: 0,
        };
        assert_eq!(
            tally(&s),
            "10 of 12 chunks done (1 resumed, 0 degraded, 1 failed, 0 deferred)"
        );
    }
}
