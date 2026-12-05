//! The bodies of the `oxy` binary's long-running work,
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
//! - [`docker`]: the local Postgres, ClickHouse and Airhouse containers
//!   `oxy start` runs, and the shutdown that removes only what this process
//!   created (from `oxy::database::docker`, domain S7-2).
//! - [`local_seed`]: the local-mode org, workspace and guest `oxy serve` seeds
//!   on boot.
//! - `dev::seed` (`dev-tools` only): `oxy dev seed`, the demo workspace,
//!   partners, tenants and platform grants.
//! - [`boot`], [`serve`] and [`worker`]: the bodies of `oxy serve` (which
//!   `oxy start` runs too) and `oxy worker`, with the worker's health listener
//!   (domain G-root-a part 2, audit B7). What they need from the composition
//!   (the deployment config, the role manifest, the migrator, the router
//!   assembly, the worker runtime and the run drivers) comes in through
//!   [`boot::BootHost`], [`serve::ServeHost`] and [`worker::WorkerHost`],
//!   which `oxy-server` implements. `oxy-server` keeps `main`, the CLI parsing
//!   and the dispatch.
//! - [`workspace_creator`]: the embedded demo workspace (`demo_project`) and the
//!   minimal `config.yml`, which local mode's `/setup` and the org seed write
//!   (from the deleted `oxy-project`, domain S7-1).
//!
//! Tier 3, and only `oxy-server` depends on it: it names nothing at tier 3
//! itself, which is what keeps the chain from `oxy-server` at four edges.

pub mod boot;
#[cfg(feature = "dev-tools")]
pub mod dev;
pub mod docker;
pub mod drivers;
pub mod local_seed;
pub mod serve;
pub mod worker;
pub mod workspace_creator;
