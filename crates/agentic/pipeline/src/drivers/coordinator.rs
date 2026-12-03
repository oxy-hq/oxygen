//! The coordinator's ports over the durable adapters (domain AC1e-0b).
//!
//! The coordinator holds ports, not the runtime state behind them, so it can
//! leave agentic-runtime for its own crate. This is the one place that builds
//! them from the adapters: the run ledger and this process's wake-ups in
//! agentic-runtime, and the durable queue.

use std::sync::Arc;

use agentic_runtime::coordinator::CoordinatorPorts;
use agentic_runtime::orchestrator::task_queue::DurableTaskQueue;
use agentic_runtime::run_ledger::{DurableRunLedger, DurableRunWakes};
use agentic_runtime::state::RuntimeState;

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
