//! The queue this surface enqueues its tasks on (a sandbox's teardown, its
//! migrations and OLTP schema, an OLTP branch's cut, reset, migrate or drop,
//! staging's migrations): the kernel `TaskQueue` port, whose one adapter
//! `oxy-server` hands in (ac1f-5), so the surface names no queue code. The
//! routes carry it in their state ([`crate::EnvironmentsState`]); the sweeps,
//! the executors and the publish adapters get it from `oxy-server`.

use std::sync::Arc;

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskSpec;
use agentic_core::task_queue::{NewTask, QueueError, TaskQueue};
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr};

/// The queue a task is enqueued on, in its caller's transaction.
pub type EnvironmentsQueue = Arc<dyn TaskQueue<DatabaseTransaction>>;

/// A database handle and the queue a task goes on through it: one argument, so
/// a function that enqueues stays within five. `C` is the connection, or the
/// transaction the task's rows join.
pub struct OnQueue<'a, C = DatabaseConnection> {
    pub db: &'a C,
    pub queue: &'a dyn TaskQueue<DatabaseTransaction>,
}

// By hand: a derive would ask `C: Copy`, and only the references are copied.
impl<C> Clone for OnQueue<'_, C> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<C> Copy for OnQueue<'_, C> {}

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
