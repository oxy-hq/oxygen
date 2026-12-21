//! The delivery task's executor: the worker side of
//! `oxy_notifications::task`, which queues it. Delivery is the push,
//! email and Slack transport, so the executor is this crate's (handed to the
//! driver through `SurfaceSeams::tasks`).

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::task_executor::{TaskExecutor, until_cancelled};
use async_trait::async_trait;
use futures::future::FutureExt;
use std::sync::Arc;

use agentic_core::task_queue::TaskQueue;
use oxy_slack_contracts::dm::SlackDirectMessages;
use sea_orm::{DatabaseConnection, DatabaseTransaction};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use oxy_notifications::task::{DeliverPayload, NOTIFICATION_DELIVER_KIND};

use crate::catalog::live::LiveBuildsPort;
use crate::task_queue::OnQueue;

pub struct NotificationDeliverExecutor {
    pub db: DatabaseConnection,
    /// The queue a quiet-hours summary is queued on, when quiet hours held a
    /// push (`TaskDeps::task_queue`).
    pub queue: Arc<dyn TaskQueue<DatabaseTransaction>>,
    /// The Slack domain's DM port (`TaskDeps::slack_messages`).
    pub slack: Arc<dyn SlackDirectMessages<DatabaseConnection>>,
    /// Which build's catalogue describes an app's send: the custom-apps
    /// `LiveBuilds` port (`TaskDeps::live_builds`).
    pub live: LiveBuildsPort,
}

#[async_trait]
impl TaskExecutor for NotificationDeliverExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let TaskSpec::Custom { kind, payload } = &assignment.spec else {
            return Err(format!(
                "unexpected spec for NotificationDeliverExecutor: {:?}",
                assignment.spec
            ));
        };
        if kind != NOTIFICATION_DELIVER_KIND {
            return Err(format!("unknown notification-delivery kind: {kind}"));
        }
        let payload: DeliverPayload = serde_json::from_value(payload.clone())
            .map_err(|e| format!("bad notification-delivery payload: {e}"))?;

        let (event_tx, event_rx) = mpsc::channel(16);
        let (outcome_tx, outcome_rx) = mpsc::channel(4);
        let db = self.db.clone();
        let queue = self.queue.clone();
        let slack = self.slack.clone();
        let live = self.live.clone();
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        tokio::spawn(async move {
            let _ = event_tx
                .send((
                    "notification_deliver_started".into(),
                    serde_json::json!({ "send_id": payload.send_id }),
                ))
                .await;
            let on = OnQueue {
                db: &db,
                queue: &*queue,
            };
            // A delivery dropped at a stop leaves the one it was sending
            // `claimed`, which nothing resends, and the ones it had not
            // reached unclaimed, which a later attempt delivers. The pushes
            // quiet hours held in it get no summary queued, as when a
            // delivery fails part way: the summary is queued after the last.
            let delivering = outcome_of(on, &live, payload.send_id, slack.as_ref());
            let _ = outcome_tx
                .send(until_cancelled(&stop, delivering).await)
                .await;
        });
        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel,
            answers: None,
        })
    }
}

/// Deliver and turn whatever happened into a terminal outcome — a panic
/// included, or the run would sit `running` with nothing left to end it.
async fn outcome_of(
    on: OnQueue<'_>,
    live: &LiveBuildsPort,
    send_id: Uuid,
    slack: &dyn SlackDirectMessages<DatabaseConnection>,
) -> TaskOutcome {
    let result =
        std::panic::AssertUnwindSafe(super::delivery::deliver_queued(on, live, send_id, slack))
            .catch_unwind()
            .await;
    match result {
        Ok(report) if report.failed == 0 => TaskOutcome::Done {
            answer: report.summary(),
            metadata: Some(serde_json::json!({ "send_id": send_id })),
        },
        // Failing the run is what schedules the retry, and the retry resends
        // only the `failed` rows.
        Ok(report) => TaskOutcome::Failed(report.summary()),
        Err(_) => {
            tracing::error!(%send_id, "notification delivery panicked");
            TaskOutcome::Failed("notification delivery panicked".to_string())
        }
    }
}
