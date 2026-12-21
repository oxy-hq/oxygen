//! Integration tests for `oxy-airconductor-worker`, in ONE binary.
//!
//! Cargo compiles every `tests/*.rs` into its own executable, each statically
//! linking the whole dependency graph — so a test *file* costs a link, not just
//! a compile. Grouping keeps that cost proportional to crates rather than to
//! files. Add a case as a `mod` below, not as a new `tests/*.rs`.
//!
//! See `internal-docs/testing.md` for the cost model. These cases drive a
//! `Worker` or `Coordinator`; they left agentic-runtime's group with the
//! worker (AC1 PR 2) and seed runs and queue rows through the runtime and the
//! queue, both dev-dependencies.

mod child_end_txn;
mod delegating_child_metadata_test;
mod duplicate_delegation_test;
mod execution_limit_test;
mod integration_tests;
mod late_child_and_recovery_status_test;
mod pending_resume_test;
mod queue_support;
mod run_done_hook_test;
mod task_end_reaches_run_test;
mod terminal_write_test;
mod worker_cap_and_wake_test;

/// A coordinator over `state`, its ports built from the durable adapters as
/// agentic-pipeline's `drivers::coordinator_ports` builds them for production.
pub(crate) fn new_coordinator(
    db: sea_orm::DatabaseConnection,
    state: std::sync::Arc<agentic_runtime::state::RuntimeState>,
    transport: std::sync::Arc<dyn agentic_core::transport::CoordinatorTransport>,
) -> oxy_airconductor_worker::coordinator::Coordinator {
    oxy_airconductor_worker::coordinator::Coordinator::new(db, coordinator_ports(&state), transport)
}

/// [`oxy_airconductor_worker::coordinator::Coordinator::from_db`] over
/// `state`, with the same ports as [`new_coordinator`].
pub(crate) async fn coordinator_from_db(
    db: sea_orm::DatabaseConnection,
    state: std::sync::Arc<agentic_runtime::state::RuntimeState>,
    transport: std::sync::Arc<dyn agentic_core::transport::CoordinatorTransport>,
    root_run_id: &str,
) -> Result<
    (
        oxy_airconductor_worker::coordinator::Coordinator,
        Vec<oxy_airconductor_worker::coordinator::PendingResume>,
    ),
    sea_orm::DbErr,
> {
    oxy_airconductor_worker::coordinator::Coordinator::from_db(
        db,
        coordinator_ports(&state),
        transport,
        root_run_id,
    )
    .await
}

fn coordinator_ports(
    state: &std::sync::Arc<agentic_runtime::state::RuntimeState>,
) -> oxy_airconductor_worker::coordinator::CoordinatorPorts {
    use std::sync::Arc;

    use agentic_runtime::run_ledger::{DurableRunLedger, DurableRunWakes};
    use oxy_airconductor::task_queue::DurableTaskQueue;

    oxy_airconductor_worker::coordinator::CoordinatorPorts {
        ledger: Arc::new(DurableRunLedger),
        ledger_tx: Arc::new(DurableRunLedger),
        store: Arc::new(DurableTaskQueue),
        store_tx: Arc::new(DurableTaskQueue),
        wakes: Arc::new(DurableRunWakes::new(Arc::clone(state))),
        observers: state.observers.clone(),
    }
}

/// What the queue's dead letters end a run through, built from the durable
/// ledger as the composition builds it, with no observers.
pub(crate) fn dead_letter_ports() -> oxy_airconductor::crud::DeadLetterPorts {
    oxy_airconductor::crud::DeadLetterPorts::new(
        std::sync::Arc::new(agentic_runtime::run_ledger::DurableRunLedger),
        agentic_runtime::state::RunObservers::none(),
    )
}
