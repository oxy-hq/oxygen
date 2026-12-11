//! Integration tests for `agentic-runtime`, in ONE binary.
//!
//! Cargo compiles every `tests/*.rs` into its own executable, each statically
//! linking the whole dependency graph — so a test *file* costs a link, not just
//! a compile. Grouping keeps that cost proportional to crates rather than to
//! files. Add a case as a `mod` below, not as a new `tests/*.rs`.
//!
//! See `internal-docs/testing.md` for the cost model.

mod adopt_queued_task_test;
mod boot_cleanup_liveness_test;
mod child_end_txn;
mod concurrent_claim_test;
mod decision_commit_ports_test;
mod delegating_child_metadata_test;
mod direct_drive_lease_test;
mod duplicate_delegation_test;
mod eviction_safety_test;
mod integration_tests;
mod late_child_and_recovery_status_test;
mod llm_usage_test;
mod memory_store_test;
mod orchestrator_run_columns_test;
mod orphaned_chat_selection_test;
mod outcome_status_skip_test;
mod pending_resume_test;
mod queue_reads_test;
mod queued_run_queue_port_test;
mod react_store_test;
mod reset_task_to_queued_test;
mod root_task_id_migration_test;
mod router_test;
mod run_done_hook_test;
mod run_event_fanout_test;
mod run_event_times_test;
mod run_feed_test;
mod run_ledger_test;
mod run_metadata_merge_test;
mod run_queue_port_test;
mod run_store_queue_state_test;
mod stale_run_cleanup_test;
mod stop_and_heartbeat_test;
mod stuck_run_sweeper_test;
mod suspension_clock_test;
mod task_end_reaches_run_test;
mod task_queue_port_test;
mod terminal_write_test;
mod thread_live_run_test;
mod thread_run_logs_test;
mod tls_smoke_test;
mod tree_scope_test;
mod unclaimed_clock_test;
mod worker_cap_and_wake_test;

/// A coordinator over `state`, its ports built from the durable adapters as
/// agentic-pipeline's `drivers::coordinator_ports` builds them for production.
pub(crate) fn new_coordinator(
    db: sea_orm::DatabaseConnection,
    state: std::sync::Arc<agentic_runtime::state::RuntimeState>,
    transport: std::sync::Arc<dyn agentic_core::transport::CoordinatorTransport>,
) -> agentic_runtime::coordinator::Coordinator {
    agentic_runtime::coordinator::Coordinator::new(db, coordinator_ports(&state), transport)
}

/// [`agentic_runtime::coordinator::Coordinator::from_db`] over `state`, with
/// the same ports as [`new_coordinator`].
pub(crate) async fn coordinator_from_db(
    db: sea_orm::DatabaseConnection,
    state: std::sync::Arc<agentic_runtime::state::RuntimeState>,
    transport: std::sync::Arc<dyn agentic_core::transport::CoordinatorTransport>,
    root_run_id: &str,
) -> Result<
    (
        agentic_runtime::coordinator::Coordinator,
        Vec<agentic_runtime::coordinator::PendingResume>,
    ),
    sea_orm::DbErr,
> {
    agentic_runtime::coordinator::Coordinator::from_db(
        db,
        coordinator_ports(&state),
        transport,
        root_run_id,
    )
    .await
}

fn coordinator_ports(
    state: &std::sync::Arc<agentic_runtime::state::RuntimeState>,
) -> agentic_runtime::coordinator::CoordinatorPorts {
    use std::sync::Arc;

    use agentic_runtime::orchestrator::task_queue::DurableTaskQueue;
    use agentic_runtime::run_ledger::{DurableRunLedger, DurableRunWakes};

    agentic_runtime::coordinator::CoordinatorPorts {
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
pub(crate) fn dead_letter_ports() -> agentic_runtime::crud::DeadLetterPorts {
    agentic_runtime::crud::DeadLetterPorts::new(
        std::sync::Arc::new(agentic_runtime::run_ledger::DurableRunLedger),
        agentic_runtime::state::RunObservers::none(),
    )
}

/// What `crud::retire_run` writes through, built from the durable adapters as
/// the composition builds it, with no observers.
pub(crate) fn retire_ports() -> agentic_runtime::crud::RetirePorts {
    agentic_runtime::crud::RetirePorts::new(
        std::sync::Arc::new(agentic_runtime::orchestrator::task_queue::DurableTaskQueue),
        std::sync::Arc::new(agentic_runtime::run_ledger::DurableRunLedger),
        agentic_runtime::state::RunObservers::none(),
    )
}
