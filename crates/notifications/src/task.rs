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
use agentic_core::run_queue::{NewRootRun, RunQueueError};
use sea_orm::{DatabaseTransaction, DbErr};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::ports::DeliveryQueue;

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
/// expects; global scope, written by `RunQueue::submit_root`) runs
/// [`NOTIFICATION_DELIVER_KIND`].
pub fn delivery_task(run_id: &str, send_id: Uuid, workspace_id: Uuid) -> Result<NewRootRun, DbErr> {
    let payload = DeliverPayload { send_id };
    let spec = TaskSpec::Custom {
        kind: NOTIFICATION_DELIVER_KIND.to_string(),
        payload: serde_json::to_value(&payload).map_err(|e| DbErr::Custom(e.to_string()))?,
    };
    Ok(NewRootRun {
        run_id: run_id.to_string(),
        workspace_id,
        name: RUN_NAME.to_string(),
        source_type: NOTIFICATION_DELIVER_KIND.to_string(),
        metadata: Some(serde_json::json!({ "trigger": "notify", "send_id": send_id })),
        spec,
        policy: Some(policy()),
    })
}

/// Queue the delivery of send `send_id`, inside the caller's transaction,
/// through the durable task queue (`queue`, the [`DeliveryQueue`] port).
pub async fn enqueue(
    txn: &DatabaseTransaction,
    queue: &DeliveryQueue,
    run_id: &str,
    send_id: Uuid,
    workspace_id: Uuid,
) -> Result<(), DbErr> {
    queue
        .submit_root(txn, delivery_task(run_id, send_id, workspace_id)?)
        .await
        .map_err(db_err)
}

/// The queue's own `DbErr` back, unchanged: a send that loses the idempotency
/// race tells a unique violation apart from any other failure
/// (`send::record_or_dedupe`), so the variant must survive the port. Anything
/// that is not a `DbErr` keeps its words.
fn db_err(e: RunQueueError) -> DbErr {
    match e.source.downcast::<DbErr>() {
        Ok(db) => *db,
        Err(other) => DbErr::Custom(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The run and its root task are what the per-surface adapters wrote before
    /// the queue became the kernel `RunQueue`: same kind, name, metadata and
    /// retry policy, the run id as given.
    #[test]
    fn the_delivery_run_keeps_its_kind_name_metadata_and_policy() {
        let send_id = Uuid::new_v4();
        let workspace_id = Uuid::new_v4();
        let run = delivery_task("run-1", send_id, workspace_id).unwrap();
        assert_eq!(run.run_id, "run-1");
        assert_eq!(run.workspace_id, workspace_id);
        assert_eq!(run.name, "Notification delivery");
        assert_eq!(run.source_type, "notification_deliver");
        assert_eq!(
            run.metadata,
            Some(serde_json::json!({ "trigger": "notify", "send_id": send_id }))
        );
        match &run.spec {
            TaskSpec::Custom { kind, payload } => {
                assert_eq!(kind, NOTIFICATION_DELIVER_KIND);
                assert_eq!(payload, &serde_json::json!({ "send_id": send_id }));
            }
            other => panic!("expected a custom task, got {other:?}"),
        }
        let retry = run.policy.and_then(|p| p.retry).expect("a retry policy");
        assert_eq!(retry.max_retries, 3);
        assert!(matches!(
            retry.backoff,
            BackoffStrategy::Exponential {
                initial_delay_ms: 30_000,
                max_delay_ms: 600_000,
            }
        ));
    }

    /// A unique violation from the queue reaches the dedupe check as itself.
    #[test]
    fn a_queue_db_error_comes_back_as_the_same_variant() {
        let err = RunQueueError {
            run_id: "r".into(),
            source: Box::new(DbErr::RecordNotInserted),
        };
        assert!(matches!(db_err(err), DbErr::RecordNotInserted));
    }

    /// Any other failure keeps its words.
    #[test]
    fn a_foreign_queue_error_keeps_its_words() {
        let err = RunQueueError {
            run_id: "r".into(),
            source: "no queue".into(),
        };
        assert!(matches!(db_err(err), DbErr::Custom(m) if m == "no queue"));
    }
}
