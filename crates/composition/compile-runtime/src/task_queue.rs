//! The queue this crate enqueues its compile tasks and its post-promote rollup
//! cycle on: the kernel `TaskQueue` port, whose one adapter `oxy-server` hands
//! in (ac1f-5), so this crate names no queue code. [`crate::reconcile::enqueue::compile_host`]
//! carries it into the host ports, [`crate::worker::CompileWorker`] and
//! [`crate::reconcile::env_pinner::EnvPinner`] hold it, and the periodic
//! branch check ([`crate::reconcile::tick`]) is handed it by its driver.

use std::sync::Arc;

use agentic_core::task_queue::{QueueError, TaskQueue};
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr};

/// The queue a compile task is enqueued on, in its caller's transaction.
pub type CompileQueue = Arc<dyn TaskQueue<DatabaseTransaction>>;

/// A database connection and the queue a task goes on through it: one
/// argument, so a function that enqueues stays within five.
#[derive(Clone, Copy)]
pub struct OnQueue<'a> {
    pub db: &'a DatabaseConnection,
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
