//! The forecast history backfill's executor half: the `metric_monitor_backfill` task the
//! `…/anomalies/backfill-forecasts` route queues ([`crate::metric_anomalies::start_backfill`]).
//! The computation is `oxy_metric_monitoring::backfill`'s; this file finds the workspace's
//! semantic model on the worker and turns what happened into the task's outcome.
//!
//! The semantic model is read in system mode over the promoted revision
//! (`WorkspaceSemantics::system_runner`, the port the Airdynamic gate reads through): a
//! worker has no request, and a backfill reads as the platform, whoever started it. A read
//! that fails, or a record command the queue refused, fails the task with its text marked
//! [`RETRYABLE`], which `backfill_policy` retries; a monitor's config or fit fails it for good,
//! and so does a backfill that builds no record command.
//!
//! A done run answers with its [`BackfillSummary`] as text (segments recorded of segments,
//! the skipped (segment, origin) pairs by reason, commands, rows, and how many it queued),
//! and carries the same counts as JSON in its metadata. The run tree
//! (`GET /api/{workspace_id}/analytics/coordinator/runs/{id}/tree`) shows the answer.
//!
//! The kind rides [`tasks`] into `SurfaceSeams::tasks`. `oxy-app` requires it by string
//! (`ANOMALY_TASK_KINDS`), so a process whose seams lack it refuses to start rather than
//! queue backfills nothing runs.

use std::sync::Arc;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::run_queue::RunQueue;
use agentic_core::task_executor::{TaskExecutor, until_cancelled};
use async_trait::async_trait;
use futures::future::FutureExt;
use oxy_metric_monitoring::backfill::{
    BackfillError, BackfillPayload, BackfillSummary, METRIC_MONITOR_BACKFILL_SOURCE_TYPE,
    RETRYABLE, commands_for, submit_all,
};
use oxy_surface_core::decision_ports::WorkspaceSemantics;
use oxy_surface_core::seams::TaskSeam;
use sea_orm::{DatabaseConnection, DatabaseTransaction};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// The task kind this file runs, for `SurfaceSeams::tasks`.
pub fn task() -> TaskSeam {
    TaskSeam {
        kind: METRIC_MONITOR_BACKFILL_SOURCE_TYPE,
        build: |deps| {
            Arc::new(MonitorBackfillExecutor {
                db: deps.db.clone(),
                semantics: deps.decision_ports.semantics.clone(),
                queue: deps.run_queue.clone(),
            })
        },
    }
}

/// Runs one `metric_monitor_backfill` task on the global-run fleet.
pub struct MonitorBackfillExecutor {
    pub db: DatabaseConnection,
    /// The workspace's semantic model in system mode.
    pub semantics: Arc<dyn WorkspaceSemantics>,
    /// Where each origin's record commands are queued: the kernel `RunQueue` port.
    pub queue: Arc<dyn RunQueue<DatabaseTransaction>>,
}

#[async_trait]
impl TaskExecutor for MonitorBackfillExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let TaskSpec::Custom { kind, payload } = &assignment.spec else {
            return Err(format!(
                "unexpected spec for MonitorBackfillExecutor: {:?}",
                assignment.spec
            ));
        };
        if kind != METRIC_MONITOR_BACKFILL_SOURCE_TYPE {
            return Err(format!("unknown monitor-backfill kind: {kind}"));
        }
        let payload: BackfillPayload = serde_json::from_value(payload.clone())
            .map_err(|e| format!("bad monitor-backfill payload: {e}"))?;

        let (event_tx, event_rx) = mpsc::channel(16);
        let (outcome_tx, outcome_rx) = mpsc::channel(4);
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let ports = Ports {
            db: self.db.clone(),
            semantics: self.semantics.clone(),
            queue: self.queue.clone(),
        };
        tokio::spawn(async move {
            let _ = event_tx
                .send((
                    "metric_monitor_backfill_started".into(),
                    serde_json::json!({
                        "workspace_id": payload.workspace_id,
                        "monitor": payload.request.monitor,
                    }),
                ))
                .await;
            let running = outcome_of(&ports, &payload);
            let _ = outcome_tx.send(until_cancelled(&stop, running).await).await;
        });

        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel,
            answers: None,
        })
    }
}

/// What one run reads and writes through.
struct Ports {
    db: DatabaseConnection,
    semantics: Arc<dyn WorkspaceSemantics>,
    queue: Arc<dyn RunQueue<DatabaseTransaction>>,
}

/// Run the backfill and turn whatever happened into a terminal outcome, a panic included.
async fn outcome_of(ports: &Ports, payload: &BackfillPayload) -> TaskOutcome {
    let workspace_id = payload.workspace_id;
    let result = std::panic::AssertUnwindSafe(backfill(ports, payload))
        .catch_unwind()
        .await;
    match result {
        Ok(Ok((summary, queued))) => TaskOutcome::Done {
            answer: format!("{summary}; queued {queued}"),
            metadata: Some(serde_json::json!({
                "workspace_id": workspace_id,
                "backfill": summary,
                "queued": queued,
            })),
        },
        Ok(Err(e)) => TaskOutcome::Failed(e),
        Err(_) => {
            tracing::error!(target: "metric_monitoring", %workspace_id, "monitor backfill panicked");
            TaskOutcome::Failed("monitor backfill panicked".to_string())
        }
    }
}

/// Every origin's commands, then each queued: what was built, and how many were queued (a
/// command a live record task already holds joins it and is not counted).
async fn backfill(
    ports: &Ports,
    payload: &BackfillPayload,
) -> Result<(BackfillSummary, usize), String> {
    let runner = (ports.semantics)
        .system_runner(&ports.db, payload.workspace_id)
        .await
        .map_err(|e| format!("{RETRYABLE}: the semantic model is not readable: {e}"))?;
    let built = commands_for(runner, payload).await.map_err(failure)?;
    let queued = submit_all(&ports.db, ports.queue.as_ref(), built.commands)
        .await
        .map_err(failure)?;
    Ok((built.summary, queued))
}

/// A failure's text, marked [`RETRYABLE`] when another attempt may succeed.
fn failure(e: BackfillError) -> String {
    match e.retryable() {
        true => format!("{RETRYABLE}: {e}"),
        false => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_metric_monitoring::backfill::backfill_policy;

    /// Whether the queue's own retry rule retries a first failure reading `why`.
    fn retries(why: &str) -> bool {
        oxy_airconductor::crud::RetryState {
            retry: backfill_policy().retry,
            spent: 0,
        }
        .next_delay(why)
        .is_some()
    }

    /// An old worker (a rolling deploy, a rollback) fails a kind it has no executor for; the
    /// policy must retry that, or the backfill ends for good on the first claim it loses.
    #[test]
    fn backfill_policy_retries_an_old_workers_refusal() {
        let refusal =
            agentic_core::task_executor::no_custom_executor(METRIC_MONITOR_BACKFILL_SOURCE_TYPE);
        assert!(retries(&refusal), "{refusal}");
        let read = failure(BackfillError::Scan(
            oxy_metric_monitoring::ScanError::FetchSeries(
                oxy_airlayer_compat::MetricTreeRunnerError::Op("warehouse busy".into()),
            ),
        ));
        assert!(read.starts_with(RETRYABLE), "{read}");
        assert!(retries(&read), "{read}");
        let fit = failure(BackfillError::Scan(
            oxy_metric_monitoring::ScanError::Detect(oxy_metric_monitoring::DetectError::NoPeriods),
        ));
        assert!(!retries(&fit), "a fit fails the same way again: {fit}");
        let config = failure(BackfillError::NotRecording("m".into()));
        assert!(!retries(&config), "{config}");
        let nothing = failure(BackfillError::RecordedNothing(BackfillSummary::default()));
        assert!(!retries(&nothing), "nothing to record is final: {nothing}");
        assert!(!retries(&agentic_core::task_executor::no_custom_executor(
            "some_other_kind"
        )));
    }

    #[test]
    fn the_seam_runs_the_backfill_kind() {
        assert_eq!(task().kind, "metric_monitor_backfill");
    }
}
