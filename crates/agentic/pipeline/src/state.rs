//! [`AgenticState`]: the agentic runtime state the host shares with every
//! agentic route and with the platform's own state (`oxy-surface-core`'s
//! `AppState::agentic_state`).
//!
//! Defined in agentic-runtime (`agentic_runtime::agentic_state`) since
//! 2026-11-27: every field is a runtime type, and the platform state holds
//! it, so it must not pull the facade into the graph
//! (`internal-docs/crate-tiers.md`, stage B). Re-exported here under its old
//! path. What the facade adds is [`new_agentic_state`], which builds it with
//! the domains' event registry.

use std::sync::Arc;

use sea_orm::DatabaseConnection;
use tokio_util::sync::CancellationToken;

pub use agentic_runtime::agentic_state::AgenticState;

use crate::platform::ThreadOwnerLookup;

/// An [`AgenticState`] with the domains' event registry
/// ([`crate::build_event_registry`]): what `AgenticState::new` built before
/// the struct moved down to agentic-runtime. `observers` is who its runs report
/// to when they end or stop for input (domain AC0b): the host passes its own,
/// a caller with no host `RunObservers::none()`.
pub fn new_agentic_state(
    shutdown_token: CancellationToken,
    db: DatabaseConnection,
    thread_owner: Arc<dyn ThreadOwnerLookup>,
    observers: agentic_runtime::state::RunObservers,
) -> AgenticState {
    AgenticState::new(
        shutdown_token,
        db,
        crate::build_event_registry(),
        agentic_runtime::agentic_state::AgenticHostPorts {
            thread_owner,
            // The runtime's adapter of the kernel `RunStore` port (domain R7).
            run_store: Arc::new(agentic_runtime::run_store::DurableRunStore::new(Arc::new(
                agentic_runtime::orchestrator::task_queue::DurableTaskQueue,
            ))),
            // No cross-process wake until the host binds its own
            // (`AgenticState::with_router`).
            router: agentic_core::task_router::noop_router(),
            run_queue: Arc::new(agentic_runtime::run_queue::DurableRunQueue::new(Arc::new(
                agentic_runtime::orchestrator::task_queue::DurableTaskQueue,
            ))),
            task_queue: Arc::new(agentic_runtime::orchestrator::task_queue::DurableTaskQueue),
            task_queue_tx: Arc::new(agentic_runtime::orchestrator::task_queue::DurableTaskQueue),
            observers,
        },
    )
}
