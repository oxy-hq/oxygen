//! The run ports the preview queue writes through (domain R7): every
//! `agentic_runs` / `agentic_task_queue` write it makes (seeding a run,
//! re-queueing a check, cancelling a superseded run's queued tasks, asking an
//! overdue run to stop and retiring it) goes through the kernel's `RunQueue`
//! and `RunControl`, so this crate does not depend on the runtime that owns
//! those tables. Each entry point takes the one port it writes through, as a
//! required parameter; the sweep, which writes through both, takes
//! [`PreviewRuns`]. `oxy-server` builds the adapters
//! (`agentic_runtime::{run_queue::DurableRunQueue, run_control::DurableRunControl}`).

use std::sync::Arc;

use agentic_core::run_control::RunControl;
use agentic_core::run_queue::{RunQueue, RunQueueError};
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr};

/// Both run ports, for the sweep ([`super::sweep::sweep`]). Required: there
/// is no default, so a caller without the adapters does not compile.
#[derive(Clone)]
pub struct PreviewRuns {
    /// Seeds a run and its root task, re-queues a root task, and cancels a
    /// run's queued tasks, each inside the caller's transaction.
    pub queue: Arc<dyn RunQueue<DatabaseTransaction>>,
    /// Asks a run to stop, and retires it.
    pub control: Arc<dyn RunControl<DatabaseConnection>>,
}

/// The queue's own `DbErr` back, unchanged, so a caller still tells a unique
/// violation from any other failure; anything else keeps its words. As
/// `oxy_notifications::task` maps the same port's error.
pub(crate) fn queue_err(e: RunQueueError) -> DbErr {
    match e.source.downcast::<DbErr>() {
        Ok(db) => *db,
        Err(other) => DbErr::Custom(other.to_string()),
    }
}
