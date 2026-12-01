//! The adapter for `oxy_app_core::notifications::ports::DeliveryQueue`: the
//! delivery run and its task on `agentic_runtime`'s durable queue, for the
//! workspace-ready notice (`github_import`). The same adapter sits
//! beside every other sending surface:
//! a surface never imports another (S3), so each surface that sends a
//! notification holds its own copy; it only writes what
//! `oxy_app_core::notifications::task` built.

use agentic_runtime::crud::{TaskScope, enqueue_task, insert_run};
use async_trait::async_trait;
use oxy_app_core::notifications::ports::{DeliveryQueue, RootTask};
use sea_orm::{DatabaseTransaction, DbErr};

/// The run row and its root task, in the caller's transaction: the task id is
/// the run id and the scope global, as [`RootTask`] says.
pub struct RuntimeQueue;

#[async_trait]
impl DeliveryQueue for RuntimeQueue {
    async fn enqueue(&self, txn: &DatabaseTransaction, task: RootTask) -> Result<(), DbErr> {
        insert_run(
            txn,
            &task.run_id,
            task.name,
            None,
            task.source_type,
            Some(task.metadata),
            task.workspace_id,
        )
        .await?;
        enqueue_task(
            txn,
            &task.run_id,
            &task.run_id,
            None,
            &task.spec,
            Some(&task.policy),
            TaskScope::Global,
        )
        .await
    }
}
