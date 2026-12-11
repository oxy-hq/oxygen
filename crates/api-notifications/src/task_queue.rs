//! The queue this surface enqueues its own tasks on: the kernel `TaskQueue`
//! port, whose one adapter `oxy-server` hands in (ac1f-5) through
//! `TaskDeps::task_queue`, so the surface names no queue code. Only the queue
//! executors hold it: the quiet-hours summary is queued by a queued delivery
//! (and moved by the summary itself), never by an inline one.

use agentic_core::task_queue::{QueueError, TaskQueue};
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr};

/// A database handle and the queue a task goes on through it: one argument, so
/// a function that enqueues stays within five.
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
