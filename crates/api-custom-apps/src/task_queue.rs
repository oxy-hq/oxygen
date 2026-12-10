//! The queue this surface enqueues its tasks on (a deleted app's usage purge,
//! a workspace's usage backfill): the kernel `TaskQueue` port, whose one
//! adapter `oxy-server` hands in (ac1f-5), so the surface names no queue code.
//! The routes carry it in their state ([`crate::CustomAppsState`]); the
//! backfill sweep gets it from `oxy-server`'s fleet job.

use std::sync::Arc;

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskSpec;
use agentic_core::task_queue::{NewTask, QueueError, TaskQueue};
use sea_orm::{DatabaseTransaction, DbErr};

/// The queue a task is enqueued on, in its caller's transaction.
pub type TaskQueueHandle = Arc<dyn TaskQueue<DatabaseTransaction>>;

/// A queue error as the `DbErr` the adapter raised, so a caller's error and
/// its text are what the queue's crud returned before the port.
pub(crate) fn queue_db_err(e: QueueError) -> DbErr {
    let QueueError { task_id, source } = e;
    match source.downcast::<DbErr>() {
        Ok(db) => *db,
        Err(other) => DbErr::Custom(format!("task queue, task {task_id}: {other}")),
    }
}

/// Queue `run_id`'s root task on `txn`: its id is the run id, it has no parent
/// and no retry policy, and it is on the global queue, claimable now.
pub(crate) async fn enqueue_root(
    queue: &dyn TaskQueue<DatabaseTransaction>,
    txn: &DatabaseTransaction,
    run_id: &str,
    spec: &TaskSpec,
) -> Result<(), DbErr> {
    let root = NewTask {
        task_id: run_id,
        run_id,
        parent_task_id: None,
        spec,
        policy: None,
        scope: TaskScope::Global,
        available_at: None,
    };
    queue.enqueue(txn, root).await.map_err(queue_db_err)
}
