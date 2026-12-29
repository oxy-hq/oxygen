//! The background drivers: what drives queued runs and the periodic work of a
//! process that runs workers, started by `oxy serve`'s boot
//! (`commands::serve_background`) and by `oxy worker`.
//!
//! - [`recovery`]: the global driver's composition. Its loops (the startup
//!   pass, the periodic loop, the latency worker, the shutdown-hook registry
//!   and the in-process gate, `OXY_INPROC_GLOBAL_WORKER`), with which kinds
//!   this process drives (`drive_policy`), the run retention sweep and the
//!   preview step, are `oxy-commands`' `drivers` since domain G-root-a
//!   (2026-12-01). What stays here is what they call at tier 3, behind the
//!   `oxy_commands::drivers::host::DriverHost` this module implements: the
//!   TaskSpec registry, the run resolver and `agentic-pipeline`'s entry points.
//! - [`periodic`]: the cloud periodic tick. It claims due workspaces from
//!   `workspace_periodic_ticks` and drives each one; `periodic::metrics` is what
//!   the worker's `GET /metrics` appends.
//! - [`fleet_jobs`]: the once-per-interval jobs, with the audit anchor
//!   (`audit_anchor`) and the weekly Postgres statement report
//!   (`statement_report`) as the binary's own.
//! - [`token_usage_flush`]: this process's per-token usage counters, written
//!   once a minute and on shutdown.
//! - [`function_hold_reconcile`]: the queue's copy of each app's function
//!   pauses, brought back to the apps' maps at boot and once a minute.
//!
//! All of it was `oxy-app`'s (`server::router::{recovery, periodic,
//! drive_policy, run_retention, fleet_jobs}` and `server::{audit_anchor,
//! token_usage_flush}`) until decompose BL1 (2026-11-23) moved it up here,
//! unchanged, once BL-W had made `serve` start the boot jobs itself. The layout
//! under `router/` is kept, so the drivers' `include_str!` wiring tests read
//! the same relative paths.

mod audit_anchor;
pub(crate) mod driver_tasks;
pub(crate) mod fleet_jobs;
pub(crate) mod function_hold_reconcile;
pub(crate) mod periodic;
#[cfg(test)]
mod pipeline_airhouse_smoke;
pub(crate) mod pipeline_control;
pub(crate) mod pipeline_fence_sweep;
pub(crate) mod pipeline_page;
pub(crate) mod pipeline_sweep;
pub(crate) mod pipeline_tasks;
pub(crate) mod recovery;
mod statement_report;
#[cfg(test)]
mod test_support;
pub(crate) mod token_usage_flush;

// The driver's context cache, `oxy-workspace-runtime`'s since decompose W4.
// Named here so the drivers' `super::workspace_cache::…` paths read as they did
// under `oxy-app`'s `router`.
use oxy_workspace_runtime::workspace_cache;
// `oxy-commands`' since G-root-a. Named here so the recovery tests'
// `super::super::drive_policy::…` paths read as they did.
#[cfg(test)]
use oxy_commands::drivers::drive_policy;

/// Where a preview run's managed-Airhouse writes go, for every resolver that
/// drives one (`CallerRunResolver::shared`): the workspace's own Airhouse
/// (`oxy_api_previews::airhouse_ports::WorkspaceAirhouse`). The workspace
/// runtime defines the port and builds none (depth E4), so this binary is the
/// one place a production preview run gets its Airhouse, and a recovery entry
/// point that is not handed it does not compile.
pub(crate) fn preview_airhouse()
-> std::sync::Arc<dyn agentic_connector::preview_airhouse::PreviewAirhousePorts> {
    oxy_api_previews::airhouse_ports::WorkspaceAirhouse::shared(
        crate::surface_contexts::previews::PreviewContextsAdapter::port(
            crate::runtime_host::runtime_host(),
        ),
    )
}

/// The resolver every recovery entry point is handed: the caller resolver
/// (`oxy-api-custom-apps-agent`, `oxy-api-custom-apps`' until domain CA3)
/// over the preview resolver (`oxy-api-previews`, on the preview Airhouse),
/// both on this binary's host ports (depth E3). The two surfaces are siblings
/// and cannot name each other, so they are composed
/// here (depth E6, 5/5). One door, so a recovery entry point cannot be handed
/// a resolver missing any of it.
pub(crate) fn run_resolver(
    db: &sea_orm::DatabaseConnection,
) -> std::sync::Arc<dyn agentic_pipeline::platform::RunPlatformResolver> {
    let host = crate::runtime_host::runtime_host();
    oxy_api_custom_apps_agent::agent_ask::caller::CallerRunResolver::shared(
        db,
        oxy_api_previews::preview_runtime::PreviewRunResolver::shared(
            db,
            preview_airhouse(),
            crate::surface_contexts::previews::PreviewContextsAdapter::port(host.clone()),
            crate::runtime_host::run_observers(),
            crate::runtime_host::task_queue(),
        ),
        crate::surface_contexts::custom_apps_agent::AgentWorkspacesAdapter::port(host),
    )
}
