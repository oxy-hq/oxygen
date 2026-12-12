//! The queue this surface enqueues its tasks on: the kernel `TaskQueue` port,
//! whose one adapter `oxy-server` hands in (ac1f-5), so the surface names no
//! queue code. The routes carry it in their state ([`crate::ExperimentState`]);
//! the tick gets it from the global driver (`TickDeps::task_queue`).

use std::sync::Arc;

use agentic_core::task_queue::{QueueError, TaskQueue};
use sea_orm::{DatabaseTransaction, DbErr};

/// The queue a task is enqueued on, in its caller's transaction.
pub type ExperimentQueue = Arc<dyn TaskQueue<DatabaseTransaction>>;

/// A database handle and the queue a task goes on through it: one argument, so
/// a function that enqueues stays within five.
#[derive(Clone, Copy)]
pub struct OnQueue<'a, C> {
    pub db: &'a C,
    pub queue: &'a dyn TaskQueue<DatabaseTransaction>,
}

/// A queue error as the `DbErr` the adapter raised, so a caller's error and
/// its text are what the queue's crud returned before the port.
pub(crate) fn queue_db_err(e: QueueError) -> DbErr {
    let QueueError { task_id, source } = e;
    match source.downcast::<DbErr>() {
        Ok(db) => *db,
        Err(other) => DbErr::Custom(format!("task queue, task {task_id}: {other}")),
    }
}
