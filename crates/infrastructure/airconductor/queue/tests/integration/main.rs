//! Integration tests for `oxy-airconductor`, in ONE binary.
//!
//! Cargo compiles every `tests/*.rs` into its own executable, each statically
//! linking the whole dependency graph — so a test *file* costs a link, not just
//! a compile. Grouping keeps that cost proportional to crates rather than to
//! files. Add a case as a `mod` below, not as a new `tests/*.rs`.
//!
//! These moved from `agentic-runtime`'s group with the queue (AC1). They seed
//! run rows through `agentic-runtime`, a dev-dependency only, and share its
//! Postgres, so they run in nextest's `serial-db` group beside it.
//!
//! See `internal-docs/testing.md` for the cost model.

mod adopt_queued_task_test;
mod concurrent_claim_test;
mod dedupe_key_test;
mod eviction_safety_test;
mod operator_control_test;
mod orphaned_chat_selection_test;
mod outcome_status_skip_test;
mod queue_crud_test;
mod reset_task_to_queued_test;
mod router_test;
mod run_event_fanout_test;
mod stop_and_heartbeat_test;
mod support;
mod tls_smoke_test;
mod tree_scope_test;
mod unclaimed_clock_test;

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
