//! The host ports this binary hands the workspace runtime (depth E3): the
//! compile runtime's lazy compile, behind `oxy_compile::LazyCompile`. Built
//! here, the composition root, and passed to `AppState`, the workspace
//! middleware's state, the drivers and the task executors as a required value.

use oxy_compile::CompileHost;
use oxy_workspace_runtime::runtime_host::RuntimeHost;

/// The compile ports `AppState::compile_host` and `TaskDeps` carry.
pub fn compile_host() -> CompileHost {
    oxy_compile_runtime::reconcile::enqueue::compile_host()
}

/// What runs a `TaskSpec::Compile`: `AppState::compile_dispatcher` and
/// `TaskDeps` carry it, and every context's host holds it.
pub fn compile_dispatcher()
-> std::sync::Arc<dyn agentic_runtime::compile_dispatch::CompileDispatcherFactory> {
    std::sync::Arc::new(crate::compile_dispatcher::OxyCompileDispatcherFactory)
}

/// The metric-monitoring ports (depth E9d): `AppState::monitoring` and
/// `TaskDeps` carry them, and every context's host holds them. A scan queues
/// its Insights delivery through the runtime's `RunQueue` adapter (domain R2).
pub fn monitoring() -> std::sync::Arc<dyn oxy_workspace_runtime::runtime_host::MonitoringAdapters> {
    oxy_metric_monitoring::monitoring::adapters(run_queue())
}

/// The runtime's `RunQueue` adapter (domain R2): where a scan, scheduled or
/// manual, queues its Insights delivery. The one place this binary names it;
/// [`monitoring`] and the metric-monitoring surface's state both take it here.
pub fn run_queue() -> std::sync::Arc<oxy_metric_monitoring::notify::DeliveryQueue> {
    std::sync::Arc::new(agentic_runtime::run_queue::DurableRunQueue)
}

/// The workspace runtime's host ports, over [`compile_host`],
/// [`compile_dispatcher`] and [`monitoring`].
pub fn runtime_host() -> RuntimeHost {
    RuntimeHost::new(oxy_workspace_runtime::runtime_host::RuntimeHostParts {
        compile: compile_host(),
        dispatcher: compile_dispatcher(),
        monitoring: monitoring(),
        revisions: oxy_app_core::app_state::compiled_revisions(),
        pool_ceiling: oxy_app_core::config::BootConfig::current()
            .airhouse_pool
            .ceiling(),
        workspace_opener: crate::workspace_ports::workspace_opener(),
        local_duckdb: crate::workspace_ports::local_duckdb(),
        feature_flags: crate::workspace_ports::feature_flags(),
    })
}

/// The Slack integration's background work (`oxy_api_slack::boot`), with the
/// host ports its Socket Mode runs build their context with and the analytics
/// driver port they run on (no rollup cache: Socket Mode has no `AppState`).
pub fn start_slack_background(
    analytics: std::sync::Arc<dyn agentic_ports::drivers::AnalyticsRuns>,
) {
    oxy_api_slack::boot::start_background(oxy_api_slack::events::execution::SlackRunHost {
        preagg: Default::default(),
        host: runtime_host(),
        analytics,
    });
}
