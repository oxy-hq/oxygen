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
mod pending_resume_test;
mod react_store_test;
mod reset_task_to_queued_test;
mod root_task_id_migration_test;
mod router_test;
mod run_done_hook_test;
mod run_event_times_test;
mod run_feed_test;
mod run_ledger_test;
mod run_metadata_merge_test;
mod stale_run_cleanup_test;
mod stop_and_heartbeat_test;
mod stuck_run_sweeper_test;
mod suspension_clock_test;
mod task_end_reaches_run_test;
mod task_queue_port_test;
mod terminal_write_test;
mod thread_live_run_test;
mod tls_smoke_test;
mod tree_scope_test;
mod unclaimed_clock_test;
mod worker_cap_and_wake_test;
