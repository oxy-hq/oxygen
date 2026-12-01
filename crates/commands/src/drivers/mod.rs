//! The global run driver, out of `oxy-server`'s `drivers` (domain G-root-a):
//!
//! - [`recovery`]: the startup pass, the periodic loop, the latency worker, the
//!   shutdown-hook registry and the in-process gate (`OXY_INPROC_GLOBAL_WORKER`).
//! - [`drive_policy`]: which queued kinds this process drives.
//! - `run_retention`: deletes finished runs past `OXY_RUN_RETENTION_DAYS`.
//! - `preview_tick`: the preview step of every driver pass.
//! - [`host`]: what the loops need from the composition root, which
//!   `oxy-server` implements: `agentic-pipeline`'s recovery and schedule entry
//!   points, the task registry, the run resolver, the periodic cloud tick.
//!
//! The rest of the drivers (the periodic cloud tick, the fleet jobs, the task
//! registry, the token-usage flush) name the surfaces or `agentic-pipeline`, so
//! they stay in `oxy-server`.

pub mod drive_policy;
pub mod host;
mod preview_tick;
pub mod recovery;
mod run_retention;

// The driver's context cache, `oxy-workspace-runtime`'s since decompose W4.
// Named here so the drivers' `super::workspace_cache::…` paths read as they did
// under `oxy-app`'s `router`.
use oxy_workspace_runtime::workspace_cache;
