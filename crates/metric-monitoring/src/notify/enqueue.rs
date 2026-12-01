//! Insights delivery's enqueue half: after a monitor scan, queue the task that
//! announces the events it newly found to the Slack channel and the people the
//! workspace's `.monitor.yml` names under `notify:`.
//!
//! The scan decides nothing about delivery. Having persisted, it calls
//! [`enqueue_if_due`], which queues one `anomaly_notify` task when the file has
//! a `notify:` block and the ledger has an unannounced event. The task (its
//! executor is `oxy-api-metric-monitoring`'s `anomaly_notify::executor`,
//! handed to the global-run driver through `SurfaceSeams::tasks`) finds the
//! org's Slack, then runs [`announce()`](super::announce()) — which claims,
//! composes, posts and records. A queued task rather than a call at the end of the scan
//! because it leaves the process and can be refused: it should have its own
//! run to read, and outlive the pod that scanned.
//!
//! **This posts to the tenant's own Slack, never to ops.** Severity is how far
//! a number moved, not whether anything is broken, which is why anomalies were
//! taken out of workspace health (`internal-docs/admin-surfaces.md`,
//! "anomalies do not vote"); none of this touches `OXY_OPS_SLACK_*`.
//!
//! What is due, and why "once", is [`ledger`]. Moved here from `oxy-app`'s
//! `server::anomaly_notify` (2026-11-21), so the scheduled scan and the manual
//! one both call the domain directly.
//! The whole feature, including rollout order: `internal-docs/anomaly-monitoring.md`
//! ("Insights delivery").

use super::{Due, NotifyConfig, ledger};
use agentic_core::delegation::TaskSpec;
use agentic_core::run_queue::{NewRootRun, RunQueue};
use chrono::Utc;
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr, TransactionTrait};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The `kind` of the delivery task, and the `source_type` of its run. The
/// persisted task-queue contract: `oxy-app` requires an executor for it by
/// string (`ANOMALY_TASK_KINDS`).
pub const ANOMALY_NOTIFY_KIND: &str = "anomaly_notify";

/// What the run is called in the Orchestrator Dashboard.
const RUN_NAME: &str = "Insights delivery";

/// Where the delivery task is queued: the kernel `RunQueue` port (domain R2),
/// inside this crate's own transaction. The composition root hands in
/// `agentic_runtime::run_queue::DurableRunQueue`.
pub type DeliveryQueue = dyn RunQueue<DatabaseTransaction>;

/// The task's payload: the `notify:` block as the scan read it. Carried rather
/// than re-read so the task needs no workspace files — it runs on whichever
/// pod drains the queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnomalyNotifyPayload {
    pub workspace_id: Uuid,
    pub notify: NotifyConfig,
}

/// Queue a delivery task if this scan's file asks for one and there is
/// something to announce. Returns the run id when a task was queued.
///
/// Never fails the caller: by now the scan is persisted and correct, and an
/// event that goes unqueued here is still due at the next scan.
pub async fn enqueue_if_due(
    db: &DatabaseConnection,
    queue: &DeliveryQueue,
    workspace_id: Uuid,
    notify: Option<&NotifyConfig>,
) -> Option<String> {
    let notify = notify?;
    let due = Due {
        workspace_id,
        min_severity: notify.min_severity,
        now: Utc::now(),
    };
    // Asked first so a quiet scan leaves no run behind: a daily "nothing new"
    // row per workspace would bury the runs that did something.
    match anything_due(db, due, notify).await {
        Ok(true) => {}
        Ok(false) => return None,
        Err(e) => {
            tracing::warn!(
                target: "metric_anomalies",
                %workspace_id,
                error = %e,
                "insights delivery: could not read the ledger; nothing queued this scan"
            );
            return None;
        }
    }
    let payload = AnomalyNotifyPayload {
        workspace_id,
        notify: notify.clone(),
    };
    match enqueue(db, queue, &payload).await {
        Ok(run_id) => Some(run_id),
        Err(e) => {
            tracing::warn!(
                target: "metric_anomalies",
                %workspace_id,
                error = %e,
                "insights delivery: could not queue the task; the next scan retries"
            );
            None
        }
    }
}

/// Whether any destination the block names has an unannounced event. Each
/// channel claims on its own, so a person added to `people` is not owed what
/// Slack already carried — only events due on the inbox channel.
async fn anything_due(
    db: &DatabaseConnection,
    due: Due,
    notify: &NotifyConfig,
) -> Result<bool, DbErr> {
    if notify.slack_channel.is_some()
        && ledger::anything_due_on(db, due, ledger::CHANNEL_SLACK).await?
    {
        return Ok(true);
    }
    if !notify.people.is_empty() && ledger::anything_due_on(db, due, ledger::CHANNEL_INBOX).await? {
        return Ok(true);
    }
    Ok(false)
}

/// Write the run row and its one task together, through `queue` in one
/// transaction. The task id is the run id — what the global-run driver expects
/// of a root task — and the port writes the run row first because the queue
/// row references it.
async fn enqueue(
    db: &DatabaseConnection,
    queue: &DeliveryQueue,
    payload: &AnomalyNotifyPayload,
) -> Result<String, DbErr> {
    let run_id = Uuid::new_v4().to_string();
    let spec = TaskSpec::Custom {
        kind: ANOMALY_NOTIFY_KIND.to_string(),
        payload: serde_json::to_value(payload).map_err(|e| DbErr::Custom(e.to_string()))?,
    };
    let metadata = serde_json::json!({
        "trigger": "monitor_scan",
        "slack_channel": payload.notify.slack_channel,
        "people": payload.notify.people.len(),
    });
    let run = NewRootRun {
        run_id: run_id.clone(),
        workspace_id: payload.workspace_id,
        name: RUN_NAME.to_string(),
        source_type: ANOMALY_NOTIFY_KIND.to_string(),
        metadata: Some(metadata),
        spec,
        policy: None,
    };
    let txn = db.begin().await?;
    queue
        .submit_root(&txn, run)
        .await
        .map_err(|e| DbErr::Custom(e.to_string()))?;
    txn.commit().await?;
    Ok(run_id)
}
