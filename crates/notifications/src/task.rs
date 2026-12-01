//! The delivery task: one `notification_deliver` run per `ctx.notify` call.
//!
//! Queued in the same transaction as the send and its signals
//! ([`super::send`]), drained by whichever pod takes it — serve or worker, both
//! register the push transport — and it outlives the function invocation that
//! queued it. What it does is `delivery::deliver_send` in
//! `oxy-api-notifications`, which also holds the executor that runs this kind
//! (handed to the driver through `SurfaceSeams::tasks`); this file is
//! the enqueue side of the queue plumbing, after `anomaly_notify`.
//!
//! **Retries resend only what failed.** A channel the provider refused is
//! recorded `failed` and the task fails, so the queue's retry policy runs it
//! again; the next attempt re-claims the `failed` rows and nothing else. A
//! delivery left `claimed` (the pod died mid-send) is never retried — it may
//! have gone, and a second push or email is worse than a missed one when the
//! inbox already holds the notification.
//!
//! Rollout: the kind and the enqueue ship together. A pod that predates it
//! fails the task as an unknown kind, and the retry lands it on one that knows.

use agentic_core::delegation::{BackoffStrategy, RetryPolicy, TaskPolicy, TaskSpec};
use sea_orm::{DatabaseTransaction, DbErr};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::ports::{DeliveryQueue, RootTask};

/// The `kind` of the delivery task, and the `source_type` of its run.
pub const NOTIFICATION_DELIVER_KIND: &str = "notification_deliver";

/// What the run is called in the Orchestrator Dashboard.
const RUN_NAME: &str = "Notification delivery";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliverPayload {
    pub send_id: Uuid,
}

/// A provider that refused is usually throttling or rotating credentials; a
/// few spaced retries cover that without resending what already went.
fn policy() -> TaskPolicy {
    TaskPolicy {
        retry: Some(RetryPolicy {
            max_retries: 3,
            backoff: BackoffStrategy::Exponential {
                initial_delay_ms: 30_000,
                max_delay_ms: 600_000,
            },
            retry_on: Vec::new(),
        }),
        fallback_targets: Vec::new(),
    }
}

/// The delivery of send `send_id`, as the queue takes it: run `run_id`, under
/// `workspace_id`, whose root task (id = the run id, as the global-run driver
/// expects) runs [`NOTIFICATION_DELIVER_KIND`].
pub fn delivery_task(run_id: &str, send_id: Uuid, workspace_id: Uuid) -> Result<RootTask, DbErr> {
    let payload = DeliverPayload { send_id };
    let spec = TaskSpec::Custom {
        kind: NOTIFICATION_DELIVER_KIND.to_string(),
        payload: serde_json::to_value(&payload).map_err(|e| DbErr::Custom(e.to_string()))?,
    };
    Ok(RootTask {
        run_id: run_id.to_string(),
        name: RUN_NAME,
        source_type: NOTIFICATION_DELIVER_KIND,
        metadata: serde_json::json!({ "trigger": "notify", "send_id": send_id }),
        workspace_id,
        spec,
        policy: policy(),
    })
}

/// Queue the delivery of send `send_id`, inside the caller's transaction,
/// through the durable task queue (`queue`, the [`DeliveryQueue`] port).
pub async fn enqueue(
    txn: &DatabaseTransaction,
    queue: &dyn DeliveryQueue,
    run_id: &str,
    send_id: Uuid,
    workspace_id: Uuid,
) -> Result<(), DbErr> {
    queue
        .enqueue(txn, delivery_task(run_id, send_id, workspace_id)?)
        .await
}
