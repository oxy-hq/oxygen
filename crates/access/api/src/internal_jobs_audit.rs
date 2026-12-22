//! The audit rows `/admin/internal-jobs/*` writes.
//!
//! Every write on this surface is a staff action on a tenant's work or on the whole
//! fleet, so each records who did it (`AuditEntry::for_request`, which also says when
//! a key or token rather than a session acted). The row is written AFTER the write
//! succeeds, best effort, as `feature_flags` does: a refused or failed action leaves
//! no row claiming it happened.
//!
//! A task's org and workspace are read BEFORE the write, because a delete removes the
//! row they are found through.

use sea_orm::{DatabaseBackend, DatabaseConnection, FromQueryResult, Statement};
use uuid::Uuid;

use oxy_surface_core::audit::{AuditEntry, RequestActor};

/// Staff asked a task's root run to stop.
pub(super) const TASK_CANCEL_REQUESTED: &str = "queue.task.cancel_requested";
/// Staff revived a dead task.
pub(super) const TASK_REENQUEUED: &str = "queue.task.reenqueued";
/// Staff deleted a dead task.
pub(super) const TASK_DELETED: &str = "queue.task.deleted";
/// Staff paused (part of) the queue.
pub(super) const QUEUE_PAUSED: &str = "queue.paused";
/// Staff lifted a pause.
pub(super) const QUEUE_RESUMED: &str = "queue.resumed";
/// Staff dropped the queued runs an org's functions kill switch held.
pub(super) const ORG_HELD_DISCARDED: &str = "queue.org_held_discarded";
/// Staff set, changed or lifted the limit on a queue lane.
pub(super) const QUEUE_LANE_LIMIT_SET: &str = "queue.lane_limit_set";
/// Staff ran the reaper by hand.
pub(super) const REAPER_RUN: &str = "queue.reaper.run";
/// Staff ran the retention sweep by hand.
pub(super) const RETENTION_RUN: &str = "queue.retention.run";

/// The `target_type` of a queue task.
const TASK_TARGET: &str = "queue_task";

/// The tenant a task belongs to, through its run. Both `None` for a system job, and
/// the workspace only when it exists (the row must not name one that is gone).
#[derive(Debug, Default, FromQueryResult)]
pub(super) struct TaskTenant {
    pub org_id: Option<Uuid>,
    pub workspace_id: Option<Uuid>,
}

/// The tenant of `task_id`, for the audit row. Best effort: a read that fails (or a
/// task that is gone) yields no tenant rather than blocking the action it describes.
pub(super) async fn task_tenant(db: &DatabaseConnection, task_id: &str) -> TaskTenant {
    let found = TaskTenant::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT w.org_id AS org_id, w.id AS workspace_id \
         FROM agentic_task_queue q \
         LEFT JOIN agentic_runs r ON q.run_id = r.id \
         LEFT JOIN workspaces w ON r.workspace_id = w.id \
         WHERE q.task_id = $1",
        [task_id.into()],
    ))
    .one(db)
    .await;
    match found {
        Ok(tenant) => tenant.unwrap_or_default(),
        Err(e) => {
            tracing::warn!(task_id, error = %e, "internal-jobs: reading a task's tenant for audit failed");
            TaskTenant::default()
        }
    }
}

/// The entry for a staff action on one task, carrying its tenant when it has one.
pub(super) fn task_entry(
    actor: &RequestActor,
    action: &'static str,
    task_id: &str,
    tenant: &TaskTenant,
) -> AuditEntry {
    let mut entry = AuditEntry::for_request(actor, action).target(TASK_TARGET, task_id, task_id);
    if let Some(org) = tenant.org_id {
        entry = entry.org(org);
    }
    if let Some(workspace) = tenant.workspace_id {
        entry = entry.workspace(workspace);
    }
    entry
}
