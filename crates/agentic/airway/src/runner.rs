//! `oxy airway-runner`: one Airway run in a process of its own, which step 4
//! of the sandbox design starts in a claimed pod
//! (`internal-docs/2026-12-16-agent-sandbox-workloads-design.md`, "1. Airway:
//! one sandbox per run").
//!
//! ```text
//! worker (parent, `parent::serve`)          runner (`oxy airway-runner`)
//! Start{spec, secrets, settings} ─────────▶ installs the deployment tier and
//!                                           the egress policy, builds the run
//!               ◀── Call ── state store reads and writes (cursor, schema),
//!                           load audit, destination DSN (per reconnect)
//! Reply ──────────────────▶
//!               ◀── Event ─ every AirwayEvent, for the run's stream
//! Cancel (optional) ──────▶
//!               ◀── Done ── the load result, or the error
//! ```
//!
//! **What goes in, and what stays out.** The runner gets the spec and this
//! run's secrets, and the settings the worker's process would otherwise read
//! from its environment (`wire::RunSettings`). The engine's other three inputs
//! stay with the worker: the state store, the destination's credential
//! provider and the event sink are its own, reached through frames. So the
//! runner holds no database handle, no encryption key and no other run's
//! secret.
//!
//! **The same run as in process.** The composition is `crate::compose`'s, the
//! one `AirwayWorker` drives, and the runner applies the same two admissions
//! (`SourceAccess`: the ambient-read scope and the public-only egress check)
//! and installs the engine's own egress policy over the same allowed hosts
//! before the source is built (`engine::install_tier`).
//!
//! **Dispatched behind `airway_sandbox`** (step 4): where the per-org flag is
//! on, `AirwayWorker` acquires an isolated environment through the isolation
//! port and runs `oxy airway-runner` there (`isolated`); off, the in-process
//! path is unchanged.
//!
//! The transport is the process's stdin and stdout, so it works over a pod's
//! exec stream whether or not the pod has a network. Nothing in the runner
//! logs to stdout: it carries frames only.

mod calls;
mod child;
mod engine;
pub mod isolated;
#[cfg(test)]
mod loopback;
pub mod parent;
mod pinned_host;
pub mod placement;
mod redact;
pub mod wire;

pub use parent::{ParentPorts, RunnerOutcome};

/// The hidden `oxy` subcommand that runs [`serve_stdio`]
/// (`crates/server/src/main.rs` dispatches it before anything else in `main`).
pub const SUBCOMMAND: &str = "airway-runner";

/// The runner exits with this when its first frame was not a `Start`.
pub const EXIT_NO_START: i32 = 65;
/// The runner exits with this when it could not report its outcome: the
/// parent stopped reading.
pub const EXIT_UNREPORTED: i32 = 74;

/// Serve one run over stdin and stdout; the process's exit status. `0` means
/// `Done` was written, whatever the run's outcome in it.
pub async fn serve_stdio() -> i32 {
    let engine = engine::AirwayEngine::for_process();
    match child::serve(tokio::io::stdin(), tokio::io::stdout(), &engine).await {
        child::Served::Done => 0,
        child::Served::NoStart => EXIT_NO_START,
        child::Served::Unreported => EXIT_UNREPORTED,
    }
}

#[cfg(test)]
#[path = "runner/loopback_tests.rs"]
mod tests;
