//! The bodies of the `oxy` binary's long-running work that need no `AppState`,
//! out of the composition root (`oxy-server`) so an ordinary edit there no
//! longer recompiles them (domain G-root-a, 2026-12-01; the measurement is
//! `DOMAIN-DESIGN.md` §14: these were among oxy-server's largest functions).
//!
//! - [`drivers`]: the global run driver. The startup pass, the periodic loop
//!   and the latency worker (`drivers::recovery`), which runs it where
//!   (`drivers::drive_policy`), the run retention sweep and the preview step.
//!   What they need from the composition, `agentic-pipeline`'s entry points,
//!   the task registry and the run resolver, comes in through
//!   [`drivers::host::DriverHost`], which `oxy-server` implements.
//! - [`local_seed`]: the local-mode org, workspace and guest `oxy serve` seeds
//!   on boot.
//! - `dev::seed` (`dev-tools` only): `oxy dev seed`, the demo workspace,
//!   partners, tenants and platform grants.
//!
//! Tier 3, and only `oxy-server` depends on it: it names nothing at tier 3
//! itself, which is what keeps the chain from `oxy-server` at four edges.

#[cfg(feature = "dev-tools")]
pub mod dev;
pub mod drivers;
pub mod local_seed;
