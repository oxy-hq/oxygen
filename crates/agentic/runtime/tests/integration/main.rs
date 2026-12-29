//! Integration tests for `agentic-runtime`, in ONE binary.
//!
//! Cargo compiles every `tests/*.rs` into its own executable, each statically
//! linking the whole dependency graph — so a test *file* costs a link, not just
//! a compile. Grouping keeps that cost proportional to crates rather than to
//! files. Add a case as a `mod` below, not as a new `tests/*.rs`.
//!
//! See `internal-docs/testing.md` for the cost model. The cases that drive a
//! `Worker` or `Coordinator` are `oxy-airconductor-worker`'s since the
//! Airconductor lift (AC1 PR 2); the queue's own are `oxy-airconductor`'s.

mod app_run_scope_test;
mod boot_cleanup_liveness_test;
mod child_end_txn;
mod db_support;
mod decision_commit_ports_test;
mod direct_drive_lease_test;
mod event_registry_test;
mod llm_usage_test;
mod memory_store_test;
mod orchestrator_run_columns_test;
mod pipeline_control_store_test;
mod pipeline_fence_store_test;
mod pipeline_run_store_test;
mod pipeline_runs_migration_test;
mod queue_availability_test;
mod queue_reads_test;
mod queue_support;
mod queued_run_queue_port_test;
mod react_store_test;
mod root_task_id_migration_test;
mod run_crud_test;
mod run_event_times_test;
mod run_feed_test;
mod run_ledger_test;
mod run_metadata_merge_test;
mod run_queue_port_test;
mod run_store_queue_state_test;
mod stale_run_cleanup_test;
mod stuck_run_sweeper_test;
mod suspension_clock_test;
mod task_queue_port_test;
mod thread_live_run_test;
mod thread_run_logs_test;

/// What the queue's dead letters end a run through, built from the durable
/// ledger as the composition builds it, with no observers.
pub(crate) fn dead_letter_ports() -> oxy_airconductor::crud::DeadLetterPorts {
    oxy_airconductor::crud::DeadLetterPorts::new(
        std::sync::Arc::new(agentic_runtime::run_ledger::DurableRunLedger),
        agentic_runtime::state::RunObservers::none(),
    )
}

/// What `crud::retire_run` writes through, built from the durable adapters as
/// the composition builds it, with no observers.
pub(crate) fn retire_ports() -> agentic_runtime::crud::RetirePorts {
    agentic_runtime::crud::RetirePorts::new(
        std::sync::Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
        std::sync::Arc::new(agentic_runtime::run_ledger::DurableRunLedger),
        agentic_runtime::state::RunObservers::none(),
    )
}
