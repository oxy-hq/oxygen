//! The feature-flags port: what a domain asks of the flag system, and the keys
//! it asks about (domain K7, DOMAIN-DESIGN §12).
//!
//! Feature flags are a generic context: the flag registry, targeting, the
//! store and the in-process cache are `oxy-feature-flags`, an adapter. A
//! domain never names that crate. It is handed a [`FeatureFlags`] and asks it
//! by key and [`FlagScope`]. `oxy-server` wires the one production
//! implementation (`oxy_feature_flags::OxyFeatureFlags`,
//! `crates/server/src/workspace_ports.rs`), so a domain's tests can hand it a
//! fake instead.
//!
//! **The port adds no semantics of its own.** Every answer is the adapter's:
//! a key the registry does not declare reads off, a cache that is not loaded
//! yet serves the registry default, and a rollout gate's deprecated
//! environment override wins when it is set. Whatever a caller does when it
//! cannot name a scope (no org to read a per-org flag for) stays the caller's.
//!
//! Only the keys an inner-tier caller reads live here. The adapter re-exports
//! each at its old path; the keys only a surface reads stay in the adapter.

use uuid::Uuid;

/// Whom a flag is read for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlagScope {
    /// No context: the flag's value for everyone no override names (the kill
    /// switch and a stored fallthrough still apply).
    Global,
    /// One org: its override, or its bucket of a split. A split assignment
    /// read this way is recorded as an exposure.
    Org(Uuid),
}

/// Reads feature flags. Synchronous: the adapter serves every read from an
/// in-process cache, with no I/O at the read site.
pub trait FeatureFlags: Send + Sync {
    /// Whether `key` serves `scope` anything but its off (or control)
    /// variant. A key the adapter does not know reads `false`.
    fn enabled(&self, key: &'static str, scope: FlagScope) -> bool;

    /// Whether the rollout gate `flag` is on for this process: its deprecated
    /// environment override when that is set, the flag (globally) otherwise.
    /// A flag with no override reads as [`Self::enabled`] with
    /// [`FlagScope::Global`].
    fn rollout_on(&self, flag: &'static str) -> bool;
}

/// Per-user memory for react runs, per org. Read for the workspace's org
/// (`OxyProjectContext::react_memory_enabled`).
pub const REACT_MEMORY: &str = "react_memory";

/// The rollout gate that fails (rather than warns on) a compile whose config
/// reads a key file on a cloud role.
pub const COMPILE_REFUSE_FILE_CREDENTIALS_FLAG: &str = "compile_refuse_file_credentials";

/// The rollout gate that fails (rather than warns on) an automation carrying a
/// retired step.
pub const COMPILE_REFUSE_RETIRED_AUTOMATION_STEPS_FLAG: &str =
    "compile_refuse_retired_automation_steps";

/// The gate that fails (rather than warns on) a compile that finds a classic
/// `*.agent.yml` file, or an automation `agent_ref` naming one. Born as a
/// flag: it has no environment override.
pub const COMPILE_REFUSE_CLASSIC_AGENTS_FLAG: &str = "compile_refuse_classic_agents";

/// App events, per org: an Oxy Function's `ctx.events.publish` and
/// `tx.events.publish` put an event in the org's outbox only where this serves
/// `on` (app events design §10, step 2). Read for the
/// publishing app's org; everywhere else a publish is refused `EventsNotEnabled`.
pub const APP_EVENTS: &str = "app_events";

/// The OLTP change stream's capture, per org (OLTP change stream design §8,
/// phase 1): a production promote installs capture on the tables an app
/// declares under `oltpChanges`, and removes it from those it no longer
/// declares, only where this serves `on`. Read for
/// the promoting app's org; off, a promote installs nothing and opens no
/// store connection for it.
pub const OLTP_CHANGES: &str = "oltp_changes";

/// The promote checks gate, per org (`internal-docs/custom-app-sandboxes.md`
/// section 5.9): where this serves `on`, a staging attempt also has `smoke` and
/// `changes`, and the checks an app requires hold a promote to production
/// (`checks_not_passed`, `checks_running`, `changes_not_seen`). Read with
/// `FlagScope::Org` and the app's org; off, a build is checked as in phase 1
/// and no check holds a move.
pub const PROMOTE_CHECKS_GATE: &str = "promote_checks_gate";

/// The Oxy Function read plane, per org
/// (`internal-docs/custom-app-function-read-plane.md`): `off`, `observe`
/// (look a result up, compare, serve fresh) or `serve` (answer from the
/// cache). Only a function that declares `reactive` is looked up at all. Read
/// as a variant with the app's org.
pub const FN_READ_PLANE: &str = "fn_read_plane";

/// Oxy Functions in a sandboxed child process, per org
/// (`internal-docs/custom-app-function-sandbox.md` §6): `off` runs an
/// invocation on an isolate thread of the admitting process, as before; `on`
/// runs it in a child process of its own. Read with the app's org by the
/// routing isolate engine. Its kill switch returns every org to `off`.
pub const FN_SANDBOX: &str = "fn_sandbox";

/// Realtime rooms in custom apps, per org (`internal-docs/custom-app-rooms.md`):
/// `off` answers `404` at `__oxy/rooms/<room>`; `on` lets an app's people open a
/// WebSocket there. Read with the app's org by the serve route.
pub const APP_ROOMS: &str = "app_rooms";

/// The isolation probe, per org (`internal-docs/isolation-port.md`):
/// `off` refuses staff's request to run it for that org's workspaces; `on` lets
/// staff queue an `isolation_probe` task, which acquires an isolated
/// environment through the isolation port, runs a command in it and records
/// the timings. Read with the workspace's org (`FlagScope::Org`) by the staff
/// route and again by the executor.
pub const ISOLATION_PROBE: &str = "isolation_probe";

/// The isolated agent task, per org (`internal-docs/isolation-port.md`, "The
/// model proxy"): `off` refuses staff's request to queue one for that org's
/// workspaces and the executor refuses a queued one; `on` lets a queued
/// `isolation_agent` task run the Claude CLI in an isolated environment that
/// reaches a model only through the platform's model proxy. Read with the
/// workspace's org (`FlagScope::Org`) by the staff route and again by the
/// executor.
pub const ISOLATION_AGENT: &str = "isolation_agent";
