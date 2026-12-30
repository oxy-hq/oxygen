//! Transport-agnostic execution infrastructure for agentic pipelines.
//!
//! Provides run lifecycle management, event persistence, SSE streaming support,
//! and the `EventRegistry` for domain-aware event processing. Used by both the
//! HTTP server (`agentic-http`) and the worker fleet that drives queued runs.
//!
//! This crate is **domain-agnostic** — it never imports analytics, builder, or
//! any domain-specific types. Domain behavior is injected via callbacks and
//! the `EventRegistry` pattern.
//!
//! # Layout
//!
//! - [`lifecycle`] — run row + event log + suspensions + SSE plumbing.
//!   The "what a run *is*" layer.
//!
//! The "how a run *executes*" half left in the Airconductor lift (AC1): the
//! durable task queue is `oxy-airconductor`'s, and the coordinator and worker
//! pool are `oxy-airconductor-worker`'s. Both reach this crate only through
//! the agentic-core ports (`RunLedger`, `RunWakes`, `TaskQueue`).
//!
//! Cross-cutting:
//! - [`migration`] — single SeaORM migrator covering the run tables and the
//!   queue tables (`seaql_migrations_orchestrator` tracking table).
//!
//! For backward compatibility with the pre-Stage-1 flat layout the
//! legacy top-level paths (`agentic_runtime::state`,
//! `agentic_runtime::crud`, etc.) are
//! re-exported below so existing callers keep working without
//! touching every import.

/// [`agentic_state::AgenticState`], the state the host shares with every
/// agentic route, and the [`agentic_state::ThreadOwnerLookup`] port it holds.
pub mod agentic_state;
/// Airway run vocabulary: leases, run summaries, backfill ranges, preview
/// samples and resets (domain R5, from `agentic-ports`).
pub mod airway;
/// Queue an app function's run (domain R5, from `agentic-ports`).
pub mod app_function_queue;
/// An app environment's hold of its own queued work: its scope, stamped on its runs.
pub mod app_hold;
/// [`automation_request::StartAutomationRequest`] (domain R5, from `agentic-ports`).
pub mod automation_request;
/// An automation run's `source_type`, its error and its ref validator.
pub mod automation_run;
/// Seed a queued automation run (domain R5, from `agentic-ports`).
pub mod automation_seed;
pub mod compile_dispatch;
pub mod cron;
/// Which runs a node drives (domain R5, from `agentic-ports`).
pub mod drive_policy;
/// The driver ports a surface starts and reads runs through, and
/// [`drivers::AgenticDrivers`] (domain R5, from `agentic-ports`).
pub mod drivers;
/// The errors a run start answers with (domain R5, from `agentic-ports`).
pub mod errors;
/// An eval run's memory (domain R5, from `agentic-ports`).
pub mod eval_memory;
/// An operator's pause of one app function, mirrored where the queue holds it (B2 PR 2c).
pub mod function_hold;
/// Queue a custom app's scheduled function (domain R5, from `agentic-ports`).
pub mod function_schedule;
pub mod lifecycle;
pub mod migration;
/// [`monitor_scan::MonitorScanPort`], the host port a workspace anomaly scan runs through.
pub mod monitor_scan;
/// An app pipeline's control runs (reset, rewind) and its stall sweeper
/// (pipelines design §8.1, §11.10).
pub mod pipeline_control_store;
/// The page fences a deleted app left in Airhouse, owed a sweep (pipelines
/// design §5.7, §11.12).
pub mod pipeline_fence_store;
/// An Airconductor pipeline's run record and its page tasks (pipelines design §5.6).
pub mod pipeline_run_store;
pub mod pipeline_schedule;
/// What an operator reads of an app pipeline's runs and cron row (pipelines
/// design §8.1).
pub mod pipeline_status_store;
/// The platform handle a run is given: [`platform::ProjectContext`],
/// [`platform::PlatformContext`] and [`platform::RunPlatformResolver`]
/// (domain R5, from `agentic-ports`).
pub mod platform;
/// [`project_host::ProjectHost`], the host piece of the facade's
/// `ProjectContext` (depth E6).
pub mod project_host;
/// The queue reads the transport serves (the run tree's outcomes, the airway
/// cancel's queue status, the workspace queue health), as plain SQL outside
/// `orchestrator/` so they stay here when the orchestrator lifts (AC1f-5).
pub mod queue_reads;
/// Queue a suspended run's answer (domain R5, from `agentic-ports`).
pub mod queued_answer;
/// A queued analytics attempt's claim-safe sequence, and a queued chat's
/// vocabulary (domain R5, from `agentic-ports`).
pub mod queued_run;
pub mod react;
/// Why a retry was refused (domain R5, from `agentic-ports`).
pub mod retry;
/// [`run_control::DurableRunControl`], the kernel `RunControl` port over the
/// run and task-queue tables (domain R7).
pub mod run_control;
/// [`run_ledger::DurableRunLedger`] and [`run_ledger::DurableRunWakes`], the
/// kernel `RunLedger` and `RunWakes` ports the orchestrator drives a run's
/// record and this process's wake-ups through (domains AC0b, AC1b).
pub mod run_ledger;
/// Who started a run, on its metadata (domain R5, from `agentic-ports`).
pub mod run_metadata;
/// [`run_queue::DurableRunQueue`], the kernel `RunQueue` port over the run
/// table and the kernel `TaskQueue` port (domain R2).
pub mod run_queue;
/// [`run_retire::retire_run`]: a run's live queue rows cancelled and its tree
/// failed on one transaction, through the queue's and the ledger's ports.
pub mod run_retire;
/// [`run_store::DurableRunStore`], the kernel `RunStore` port over the run and
/// queue tables (domain R7).
pub mod run_store;
pub mod schedules;
/// [`usage::LlmUsageReport`] (domain R5, from `agentic-ports`).
pub mod usage;

// ── The runtime vocabulary, in `agentic-core` since domain R1 ──────────────
//
// What a run asks of its host, who it runs for, the preview it runs in, the
// airway start request, the preagg cycle's events and the customer-run
// predicate: types, traits and pure functions, so they live in the kernel and
// a domain names them without depending on this crate. Re-exported at their
// old `agentic_runtime::<module>` paths so existing callers keep resolving.
pub use agentic_core::{
    airway_request, customer_runs, preagg_event, preview_names, preview_sample, preview_scope,
    requester, step_review, workspace_host,
};

// The run vocabulary that came out of `agentic-ports` when it dissolved
// (domain R5) and needs nothing of this crate: the kernel's, re-exported here
// so a caller that may name only this crate (`agentic-http`) still reaches it.
pub use agentic_core::{app_function_task, automation_runs, schedule_fire, thinking_mode};

// ── Back-compat top-level paths ────────────────────────────────────────────
//
// These flatten `lifecycle` back into the pre-Stage-1 surface so the
// external `agentic_runtime::<flat>::…` imports across
// analytics/automation/pipeline/http keep compiling. New code should prefer
// the explicit `lifecycle::…` paths so the layering shows up in `use`
// statements.

pub use lifecycle::{event_registry, handle, state};

/// The hub-carrying `spawn` / `spawn_blocking` the agentic crates use in
/// place of tokio's, re-exported for `agentic-http`: it may name this crate
/// but not `agentic-core`, and its handlers spawn too.
pub use agentic_core::hub_task;

/// The lifecycle entities under the legacy `agentic_runtime::entity::*` path.
/// The queue's (`task_queue`, `task_outcome`) are `oxy_airconductor::entity`'s.
pub mod entity {
    pub use crate::lifecycle::entity::{run, run_event, run_suspension, schedule};
}

/// The lifecycle CRUD modules under the legacy `agentic_runtime::crud::*`
/// path. The queue's crud (enqueue, claim, outcomes, recovery, dead letters)
/// is `oxy_airconductor::crud`'s since the Airconductor lift (AC1). Submodule paths and re-exported
/// free functions both stay reachable so callers don't have to choose
/// between `agentic_runtime::crud::insert_event` and
/// `agentic_runtime::crud::events::insert_event`.
pub mod crud {
    pub use crate::lifecycle::crud::{
        AirwayTableSummary, AutomationStepSummary, EventRow, LlmTokenSummary, LlmTokenSummaryByRun,
        RunLog, ScheduleDurationBaseline, ThreadHistoryTurn, TimedEventRow, ToolExchangeRow,
        airway_table_summary_for_run, append_events, automation_step_summary_for_run,
        batch_insert_events, delete_events_from_seq, fetch_duration_baselines,
        get_active_root_runs, get_all_events, get_all_events_for_runs, get_effective_run_state,
        get_events_after, get_max_seq, get_resumable_root_runs, get_run, get_run_by_thread,
        get_run_in_workspace, get_run_logs, get_runs_by_thread, get_suspension,
        get_suspension_with_start, get_thread_history, get_thread_history_before,
        get_thread_history_with_events, heartbeat_driver, insert_event, insert_run,
        insert_run_with_parent, insert_run_with_schedule, is_cancel_requested, list_active_runs,
        list_recent_runs, list_runs_filtered, llm_usage_for_run, llm_usage_for_runs,
        load_task_tree, load_task_tree_in_workspace, merge_run_metadata, merge_task_metadata,
        notify_run_events, notify_run_events_best_effort, release_driver, request_cancel,
        runs_in_workspace, thread_has_live_run, try_acquire_driver, update_run_done,
        update_run_failed, update_run_running, update_run_suspended,
        update_run_terminal_from_events, update_task_status, upsert_suspension,
    };
    pub use crate::lifecycle::crud::{
        DRIVER_LEASE_TTL_SECS, PREVIEW_STAMP_KEY, RUN_ENVIRONMENT_KEY, cleanup_stale_runs,
        clear_run_error, customer_run_sql, fail_undriven_run, is_preview_stamped, now,
        reset_run_for_retry, transition_run, transition_run_in, user_facing_status,
    };
    pub use crate::lifecycle::crud::{
        boot_cleanup, events, guarded, queries, runs, suspension, task_tree,
    };
    pub use crate::lifecycle::crud::{
        complete_child_run, complete_run_with_lost_outcome, fail_tree, fail_unheld_tree,
        get_max_child_counter, get_run_answer, increment_attempt, insert_child_run,
        mark_recovery_failed, owning_run_id, suspend_with_data_txn,
        update_task_status_merging_metadata,
    };
    pub use crate::run_retire::{RetirePorts, retire_run};
}
