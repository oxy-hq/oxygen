//! The agentic platform handle and the vocabulary callers name, below
//! `agentic-pipeline`.
//!
//! `agentic-pipeline` composes the domains (analytics, automation, airway) and
//! sits at tier 3 since depth agentic-4 C1, used only by `oxy-server`. What its callers name
//! without needing a domain moves here, a tier-2 crate on the same tier-1
//! pieces the domains use, so a caller can depend on this crate instead of the
//! composition (`internal-docs/crate-tiers.md`, depth agentic-4).
//!
//! - [`platform`]: [`platform::ProjectContext`] and
//!   [`platform::PlatformContext`], the full handle a run is given, plus
//!   [`platform::RunPlatformResolver`] (A1).
//! - Run vocabulary (A2): [`thinking_mode`], [`errors`], [`source_types`],
//!   [`run_metadata`], [`automation_request`], [`app_function_task`].
//! - Domain-free run behaviour (A2): [`automation_seed`],
//!   [`function_schedule`] and [`app_function_queue`] seed queued runs, [`queued_answer`] queues a
//!   suspended run's answer, [`drive_policy`] decides which runs a node
//!   drives, [`usage`] reads a run's token usage, and [`one_shot`] runs a
//!   single model call.
//! - [`queued_run`] (B0): a queued analytics attempt's claim-safe sequence,
//!   over the required `ExecutionStamp` port, and a queued chat's vocabulary.
//! - [`drivers`] (B1): the four driver ports a surface starts and reads runs
//!   through, and [`drivers::AgenticDrivers`], which `oxy-server` builds and
//!   passes to every surface as a required argument. Their vocabulary:
//!   [`airway`], [`automation_runs`], [`retry`], [`schedule_fire`],
//!   [`eval_memory`].
//!
//! An item moved out of `agentic-pipeline` stays re-exported there at its old
//! path only while a crate in the workspace still names it there (C1); the
//! driver ports are new, and pipeline implements them (`drivers`).

pub mod airway;
pub mod app_function_queue;
pub mod app_function_task;
pub mod automation_request;
pub mod automation_runs;
pub mod automation_seed;
pub mod drive_policy;
pub mod drivers;
pub mod errors;
pub mod eval_memory;
pub mod function_schedule;
pub mod one_shot;
pub mod platform;
pub mod queued_answer;
pub mod queued_run;
pub mod retry;
pub mod run_metadata;
pub mod schedule_fire;
pub mod source_types;
pub mod thinking_mode;
pub mod usage;
