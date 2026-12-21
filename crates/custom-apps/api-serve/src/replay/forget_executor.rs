//! The worker side of [`super::forget_task`]: run the follow-up pass of a
//! viewer's privacy delete and report how many late chunks it removed.

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskOutcome};
use agentic_core::task_executor::{TaskExecutor, until_cancelled};
use async_trait::async_trait;
use oxy_observability::AppKey;
use sentry::SentryFutureExt;
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::forget::forget_received_by;
use super::forget_task::ReplayForgetTask;

pub struct ReplayForgetExecutor;

#[async_trait]
impl TaskExecutor for ReplayForgetExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let task = ReplayForgetTask::from_spec(&assignment.spec)?;
        let (event_tx, event_rx) = mpsc::channel(1);
        let (outcome_tx, outcome_rx) = mpsc::channel(1);
        let hub = oxy_telemetry::sentry_filter::custom_app_hub();
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        tokio::spawn(
            async move {
                // A pass dropped at a stop has deleted some of what arrived
                // late and not the rest; every step is a delete of what had
                // arrived by a time, so a later pass removes the rest.
                let outcome = until_cancelled(&stop, run_task(&task)).await;
                let _ = outcome_tx.send(outcome).await;
                drop(event_tx);
            }
            .bind_hub(hub),
        );
        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel,
            answers: None,
        })
    }
}

async fn run_task(task: &ReplayForgetTask) -> TaskOutcome {
    let Some(store) = oxy_observability::global::get_global().and_then(|s| s.session_insights())
    else {
        return TaskOutcome::Failed("session capture is not configured".to_string());
    };
    let (org_id, app_id) = (task.org_id.to_string(), task.app_id.to_string());
    let app = AppKey {
        org_id: &org_id,
        app_id: &app_id,
    };
    match forget_received_by(store, app, &task.user_id, task.received_by_ms).await {
        Ok(found) => {
            tracing::info!(%app_id, found, "recording delete follow-up done");
            TaskOutcome::Done {
                answer: format!("{found} chunk(s) that arrived late removed"),
                metadata: Some(json!({ "app_id": task.app_id, "found": found })),
            }
        }
        Err(why) => {
            tracing::warn!(%app_id, "recording delete follow-up failed: {why}");
            TaskOutcome::Failed(why)
        }
    }
}
