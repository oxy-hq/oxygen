//! The pre-aggregation runtime's domain half, out of `oxy-app`'s `server`
//! (`internal-docs/domain-boundaries.md`, "End state: no `oxy-app`"): below
//! `oxy-app`, no routes, no migrator. It owns no entities.
//!
//! - [`freshness`] decides whether a rollup is STALE (an `every:` cadence or a
//!   `sql:` probe, through the in-memory cache, the manifest and the ledger).
//! - [`rebuild`] rebuilds one stale rollup: CTAS, pull, manifest and cache.
//!   `built_table` drops the warehouse table the build made once it is done
//!   with it, and `leftover_tables` sweeps an Airhouse rollup schema of the
//!   ones earlier builds left (off unless `OXY_PREAGG_LEFTOVER_SWEEP` is set).
//! - [`retract`] removes a rollup's artifacts (a zero-row rebuild, a wrong
//!   builder) under the manifest's publish lock.
//! - [`generation`] is the builder-generation lever: the sweep that retracts
//!   what an older builder stored wrongly.
//! - [`worker_config`] is the per-task bag the cycle threads through them.
//! - [`manifest_lock`] is the per-workspace manifest write lock a cycle holds
//!   to publish. `oxy-app`'s `preagg_executor` imports it from here.
//! - The compile worker's post-promote nudge (enqueue a cycle when a promote
//!   declared a rollup hash the previous revision did not) moved to its only
//!   caller, `oxy_compile_runtime::preagg_promote` (2026-11-27), so this crate
//!   no longer needs `agentic-pipeline` (`internal-docs/crate-tiers.md`).
//!
//! - [`cycle`] is one `preagg_cycle` task's body (`run_preagg_task`), its
//!   request (`PreaggCycleRequest`, `RollupTarget`) and its rollup resolution.
//!   (`oxy-app`'s `server::preagg_executor` re-export went in decompose SHM.)
//!
//! The executor shell, `PreaggTaskExecutor` and `build_task_config`, is
//! `oxy_api_semantic::preagg_executor` (out of `oxy-workspace-runtime` in depth
//! step E2): it builds an `OxyProjectContext` per task. What this crate needs of
//! a workspace is a [`cycle::CycleHost`]: a [`ConnectorProvider`] (its
//! `get_connector`, for the rebuilds and the refresh-key probes), plus a
//! [`cycle::CycleWorkspace`] for `is_database_configured` and `load_views` (the
//! compiled scan source's views), which `oxy-api-semantic` implements in its
//! `PreaggViews` adapter.
//!
//! `ConnectorProvider` is the connector piece of the workspace (T1,
//! `agentic-connector`), bound on directly with no adapter: `get_connector` is
//! the only workspace call this crate makes. It used to name automation's
//! `WorkspaceContext` for that one method; depth P1 dropped it, and the cycle's
//! `PreaggEvent` moved to `agentic-runtime` (and on to `agentic-core` in domain
//! R1), so this crate no longer depends on `agentic-automation` (a T2 -> T2
//! line) or `agentic-runtime`.
//!
//! [`ConnectorProvider`]: agentic_connector::ConnectorProvider

pub(crate) mod built_table;
pub mod cycle;
pub mod freshness;
pub mod generation;
pub(crate) mod leftover_tables;
pub mod manifest_lock;
pub mod rebuild;
pub mod retract;
pub mod warehouse;
pub mod worker_config;

#[cfg(test)]
mod warehouse_table_tests;
