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

/// The react analytics runtime, per org. On by default; off, a served chat
/// runs on the FSM. Read for the workspace's org (`OxyProjectContext`).
pub const REACT_RUNTIME: &str = "react_runtime";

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
