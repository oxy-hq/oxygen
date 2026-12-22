//! Integration tests for `agentic-pipeline`, in ONE binary.
//!
//! Cargo compiles every `tests/*.rs` into its own executable, each statically
//! linking the whole dependency graph — so a test *file* costs a link, not just
//! a compile. Grouping keeps that cost proportional to crates rather than to
//! files. Add a case as a `mod` below, not as a new `tests/*.rs`.
//!
//! See `internal-docs/testing.md` for the cost model.

mod airway_config_test;
mod airway_cursor_reset_test;
mod airway_recovery_test;
mod airway_reset_in_place_resume_test;
mod airway_retry_count_test;
mod airway_run_history_scope_test;
mod airway_run_test;
mod analytics_execution_stamp_test;
mod app_hold_test;
mod app_pause_hold_test;
mod automation_airway_admission_test;
mod automation_cache_resume_test;
mod automation_recovery_test;
mod backfill_observers_test;
mod builder_removed_task_test;
mod children_done_resume_test;
mod commit_decision_test;
mod concurrency_group_test;
mod drive_policy_test;
mod drivers_port_test;
mod function_pause_hold_test;
mod function_retries_test;
mod graceful_shutdown_relabel_test;
mod integration_tests;
mod lane_limit_test;
mod memory_merge_task_test;
mod orphaned_chat_recovery_test;
mod preview_airway_sample_test;
mod preview_run_recovery_test;
mod queued_analytics_park_test;
mod react_resume;
mod run_platform_resolver_test;
mod scheduler_test;
mod seed_atomicity_test;
mod starting_run_recovery_test;
mod suspended_root_requeue_test;
