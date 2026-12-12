//! What the Airhouse connection pool reads about its deployment: the type,
//! its default and the ceiling value the pool takes.
//!
//! In the kernel since depth E10 (it was `oxy_surface_core::config::airhouse_pool`),
//! so that `oxy-workspace-runtime`'s pool can take the ceiling as a required
//! value without naming `oxy-surface-core`. The PARSE stays in
//! `oxy_surface_core::config::airhouse_pool`: every `OXY_*` read is that central
//! module's (`crates/tooling/guards/tests/integration/env_reads/`).

/// The pool's process-wide connection ceiling.
///
/// One knob for now. The pool's other settings
/// (`OXY_AIRHOUSE_POOL_CONNS_PER_IDENTITY`, `..._IDLE_SECS`,
/// `..._MAX_IDENTITIES`, `..._MAX_APP_IDENTITIES`,
/// `..._MAX_PREVIEW_IDENTITIES`, `..._DISABLED`) are still read where they are
/// used and sit in the env-read backlog; this is the concern they belong in
/// when that backlog shrinks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AirhousePoolConfig {
    /// `OXY_AIRHOUSE_POOL_MAX_LIVE_CONNS`: how many Airhouse connections one
    /// Oxy process may hold open at once, across the analytics path,
    /// `ctx.airhouse` and workspace previews together.
    ///
    /// This is the only setting that bounds the **total**: the pool's identity
    /// caps are per identity or per identity class, and nothing can see their
    /// product. Airhouse's shared data plane admits a bounded number of
    /// connections per pod across all tenants, so without a ceiling one Oxy
    /// process can exhaust it by itself.
    ///
    /// The default is a conservative backstop, not a sized value: the data
    /// plane's own admission cap and replica count are not configured in this
    /// repository. Size it per deployment — see
    /// `internal-docs/airhouse-connection-scaling.md`.
    pub max_live_conns: usize,
}

/// The default ceiling. See [`AirhousePoolConfig::max_live_conns`] for why this
/// is a backstop rather than a tuned figure.
pub const DEFAULT_MAX_LIVE_CONNS: usize = 24;

impl Default for AirhousePoolConfig {
    fn default() -> Self {
        Self {
            max_live_conns: DEFAULT_MAX_LIVE_CONNS,
        }
    }
}

impl AirhousePoolConfig {
    /// The ceiling, as the pool's connect path takes it.
    pub fn ceiling(&self) -> PoolCeiling {
        PoolCeiling(self.max_live_conns)
    }
}

/// How many Airhouse connections this process may hold open at once: the size
/// of the pool's process-wide budget.
///
/// A required argument of every connect that draws on the budget, and built
/// only from the deployment's configuration ([`AirhousePoolConfig::ceiling`]),
/// so there is no `Default` that could stand in for a missing wire. The budget
/// is sized from the first connect's ceiling; every caller passes the same
/// process configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolCeiling(usize);

impl PoolCeiling {
    /// The number of permits.
    pub fn get(self) -> usize {
        self.0
    }
}
