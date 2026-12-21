//! The two forwarders a running task has: a stop from the transport into the
//! task's own token, and the task's events out to the coordinator. Each is a
//! spawned loop [`super::Worker::handle_task`] holds a handle to.

use std::sync::Arc;

use agentic_core::hub_task::spawn_with_hub;
use agentic_core::transport::{WorkerMessage, WorkerTransport};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Cancel `task_cancel`, the executing task's token, when the transport
/// cancels the claim (a Stop, a peer's cancel, a lost claim).
pub(super) fn cancellation(
    claim_cancel: CancellationToken,
    task_cancel: CancellationToken,
    task_id: String,
) -> JoinHandle<()> {
    spawn_with_hub(async move {
        claim_cancel.cancelled().await;
        tracing::info!(target: "worker", task_id = %task_id, "cancellation forwarded to executing task");
        task_cancel.cancel();
    })
}

/// Send each of the task's events to the coordinator, until the task drops
/// its sender or the transport refuses one.
pub(super) fn events(
    transport: Arc<dyn WorkerTransport>,
    task_id: String,
    mut events: mpsc::Receiver<(String, Value)>,
) -> JoinHandle<()> {
    spawn_with_hub(async move {
        while let Some((event_type, payload)) = events.recv().await {
            let event = WorkerMessage::Event {
                task_id: task_id.clone(),
                event_type,
                payload,
            };
            if transport.send(event).await.is_err() {
                break;
            }
        }
    })
}
