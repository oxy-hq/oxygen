//! What the coordinator does to a run's record and its queue rows, and tells
//! this process about it, held as ports (domain AC1b, AC1e-0b).
//!
//! The coordinator writes the run record (events, statuses, suspensions, a
//! delegated child's row) through `RunLedger`, a child's end through
//! `RunLedgerTx` and `TaskStore` on one transaction, rings this process's
//! streams and fills its status cache through `RunWakes`, and tells the
//! host's observers when a root ends or stops for input. The composition
//! (agentic-pipeline, and the test harnesses) builds these from the durable
//! adapters; the coordinator names none of them, nor the `RuntimeState`
//! behind `RunWakes`, so it can leave for its own crate (AC1).

use std::sync::Arc;

use agentic_core::run_ledger::{LedgerError, RunLedger, RunLedgerTx, RunWakes};
use agentic_core::run_observers::RunObservers;
use agentic_core::task_queue::{QueueError, TaskStore};
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr};

/// The coordinator's ports onto the run record, the queue and this process.
#[derive(Clone)]
pub struct CoordinatorPorts {
    /// The run record, on the coordinator's connection.
    pub ledger: Arc<dyn RunLedger<DatabaseConnection>>,
    /// The run record's half of a write that spans both tables.
    pub ledger_tx: Arc<dyn RunLedgerTx<DatabaseTransaction>>,
    /// The queue's reads and writes, on the coordinator's connection.
    pub store: Arc<dyn TaskStore<DatabaseConnection>>,
    /// The queue's half of a write that spans both tables.
    pub store_tx: Arc<dyn TaskStore<DatabaseTransaction>>,
    /// This process's wake-ups and status cache.
    pub wakes: Arc<dyn RunWakes>,
    /// The host's observers of a root's end or stop.
    pub observers: RunObservers,
}

/// A run-record port's error as the store's: the `DbErr` it wraps when it
/// wraps one, so a log reads as it did before the write went through the port.
pub(super) fn ledger_store_err(e: LedgerError) -> DbErr {
    match e.source.downcast::<DbErr>() {
        Ok(db_err) => *db_err,
        Err(other) => DbErr::Custom(format!("run ledger, run {}: {other}", e.run_id)),
    }
}

/// A queue port's error as the store's, the same way.
pub(super) fn queue_store_err(e: QueueError) -> DbErr {
    match e.source.downcast::<DbErr>() {
        Ok(db_err) => *db_err,
        Err(other) => DbErr::Custom(format!("task queue, task {}: {other}", e.task_id)),
    }
}
