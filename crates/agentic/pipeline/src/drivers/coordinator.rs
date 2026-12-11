//! The coordinator's and the queue's ports over the durable adapters (domain
//! AC1e-0b, AC1e-0c).
//!
//! The coordinator holds ports, not the runtime state behind them, so it can
//! leave agentic-runtime for its own crate; the queue's dead letters and the
//! retire likewise. This is the one place in the pipeline that builds them
//! from the adapters: the run ledger and this process's wake-ups in
//! agentic-runtime, and the durable queue.

use std::sync::Arc;

use agentic_core::task_queue::{QueueError, TaskQueue};
use agentic_core::task_router::TaskRouter;
use agentic_runtime::crud::RetirePorts;
use agentic_runtime::run_ledger::{DurableRunLedger, DurableRunWakes};
use agentic_runtime::state::{RunObservers, RuntimeState};
use oxy_airconductor::crud::DeadLetterPorts;
use oxy_airconductor::task_queue::DurableTaskQueue;
use oxy_airconductor::transport::DurableTransport;
use oxy_airconductor_worker::coordinator::CoordinatorPorts;
use sea_orm::{DatabaseConnection, DbErr};

/// The durable queue as the kernel `TaskQueue` port, for the pipeline's own
/// enqueues and queue reads (ac1f-5): this module is the one place the pipeline
/// names the adapter.
pub(crate) const TASK_QUEUE: &DurableTaskQueue = &DurableTaskQueue;

/// Whether `task_id` has a queue row (`queued` or `claimed`; a finished task's
/// row is gone), read through [`TASK_QUEUE`]; a failed read is the adapter's
/// `DbErr`.
pub(crate) async fn has_queue_entry(db: &DatabaseConnection, task_id: &str) -> Result<bool, DbErr> {
    TASK_QUEUE
        .entry(db, task_id)
        .await
        .map(|entry| entry.is_some())
        .map_err(queue_db_err)
}

/// A [`task_queue`] error as the `DbErr` the adapter raised, so a caller's
/// error and its text are what the queue's crud returned before the port.
pub(crate) fn queue_db_err(e: QueueError) -> DbErr {
    let QueueError { task_id, source } = e;
    match source.downcast::<DbErr>() {
        Ok(db) => *db,
        Err(other) => DbErr::Custom(format!("task queue, task {task_id}: {other}")),
    }
}

/// A coordinator's ports over `state`: the run record and the queue in
/// Postgres, `state`'s wake-ups and status cache, and the observers `state`
/// was built with.
pub fn coordinator_ports(state: &Arc<RuntimeState>) -> CoordinatorPorts {
    CoordinatorPorts {
        ledger: Arc::new(DurableRunLedger),
        ledger_tx: Arc::new(DurableRunLedger),
        store: Arc::new(DurableTaskQueue),
        store_tx: Arc::new(DurableTaskQueue),
        wakes: Arc::new(DurableRunWakes::new(Arc::clone(state))),
        observers: state.observers.clone(),
    }
}

/// A durable transport over `db`, scoped to `root_task_id` (`None` claims
/// nothing scoped) and woken by `router`, whose dead letters and reaper end a
/// run through the run ledger in Postgres and tell `observers`.
pub fn transport(
    db: DatabaseConnection,
    router: Arc<dyn TaskRouter>,
    root_task_id: Option<String>,
    observers: &RunObservers,
) -> Arc<DurableTransport> {
    DurableTransport::with_router(db, router, root_task_id, &dead_letter_ports(observers))
}

/// [`agentic_runtime::crud::retire_run`] through [`retire_ports`]: the run's
/// live queue rows cancelled and its tree failed on one transaction, then
/// `observers` told.
pub async fn retire_run(
    db: &DatabaseConnection,
    run_id: &str,
    reason: &str,
    observers: &RunObservers,
) -> Result<(), DbErr> {
    agentic_runtime::crud::retire_run(db, run_id, reason, &retire_ports(observers)).await
}

/// What a transport's dead letters and the reaper end a run through: the run
/// ledger in Postgres, and `observers`.
pub fn dead_letter_ports(observers: &RunObservers) -> DeadLetterPorts {
    DeadLetterPorts::new(Arc::new(DurableRunLedger), observers.clone())
}

/// What `crud::retire_run` writes through: the queue and the run ledger in
/// Postgres, on its one transaction, and `observers`.
pub fn retire_ports(observers: &RunObservers) -> RetirePorts {
    RetirePorts::new(
        Arc::new(DurableTaskQueue),
        Arc::new(DurableRunLedger),
        observers.clone(),
    )
}
