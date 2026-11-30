//! The agentic platform handle and the vocabulary callers name, below
//! `agentic-pipeline`.
//!
//! `agentic-pipeline` composes the domains (analytics, automation, airway) and
//! is headed for tier 3, used only by `oxy-server`. What its callers name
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
//!
//! Every item is re-exported by `agentic-pipeline` at its old path.

pub mod app_function_queue;
pub mod app_function_task;
pub mod automation_request;
pub mod automation_seed;
pub mod drive_policy;
pub mod errors;
pub mod function_schedule;
pub mod one_shot;
pub mod platform;
pub mod queued_answer;
pub mod queued_run;
pub mod run_metadata;
pub mod source_types;
pub mod thinking_mode;
pub mod usage;
