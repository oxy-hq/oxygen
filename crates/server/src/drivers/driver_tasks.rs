//! The task kinds whose executors need the driver ports (depth agentic-4, B2).
//!
//! A surface's `TaskSeam` builds its executor from `oxy_app_core::seams::TaskDeps`,
//! which cannot carry `AgenticDrivers` (app-core may not name `agentic-ports`).
//! So an executor that runs agents is registered here, by this root, from the
//! same deps plus the drivers `build_custom_task_registry` is handed
//! (`agentic_surface::CustomTasks`). Each kind is therefore registered on every
//! driver unconditionally: it cannot be left out of a composition, so it no
//! longer needs `require_task_kinds`' check.

use std::sync::Arc;

use agentic_ports::drivers::AgenticDrivers;
use agentic_runtime::worker::CustomTaskRegistry;
use oxy_app_core::seams::TaskDeps;
use oxy_workspace_runtime::runtime_host::RuntimeHost;

/// The host ports an executor's contexts are built with, from `deps`, as a
/// seam's `build` makes them.
fn host(deps: &TaskDeps<'_>) -> RuntimeHost {
    RuntimeHost::new(
        deps.compile_host.clone(),
        deps.compile_dispatcher.clone(),
        deps.monitoring.clone(),
        deps.compiled_revisions.clone(),
        oxy_app_core::config::BootConfig::current()
            .airhouse_pool
            .ceiling(),
    )
}

/// Register the executors that run agents through `drivers`.
pub(super) fn register(
    reg: &mut CustomTaskRegistry,
    deps: &TaskDeps<'_>,
    drivers: &AgenticDrivers,
) {
    // One workspace's health eval: its smoke test's agent probe runs headless.
    reg.register(
        oxy_api_workspace_health::executor::HEALTH_EVAL_KIND,
        Arc::new(oxy_api_workspace_health::executor::HealthEvalTaskExecutor {
            db: deps.db.clone(),
            host: host(deps),
            analytics: drivers.analytics.clone(),
        }),
    );
    // One eval run: its agents run headless, and its notes merge.
    reg.register(
        oxy_api_eval::runs::executor::EVAL_RUN_KIND,
        Arc::new(oxy_api_eval::runs::executor::EvalRunExecutor {
            db: deps.db.clone(),
            host: host(deps),
            // A served chat's rollups: an eval scores the answer a chat gives.
            preagg: deps.preagg.clone(),
            analytics: drivers.analytics.clone(),
        }),
    );
}
