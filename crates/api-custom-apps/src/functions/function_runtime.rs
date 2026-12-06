//! The boot step that publishes the function limits, and the decision host.
//! The runtime `oxy-app` runs a `/fn` request through is the serve route's
//! (`serve::function_request::Runtime`, custom-apps split B5).

use std::sync::Arc;

use oxy_surface_core::function_seam::FunctionQueryExecutor;

/// Opens decision modules for `oxy-app`'s decision runs
/// (`SurfaceSeams::decision_host`), their loaders reading through `executor`
/// as a function's host does. `None` on a build without the V8 runtime.
pub fn decision_host(
    executor: Arc<dyn FunctionQueryExecutor>,
    usage_sink: Arc<dyn oxy_custom_apps::usage_airhouse::UsageSink>,
    app_events: Arc<dyn oxy_custom_apps_data::ports::AppEventsHost>,
    env_homes: Arc<dyn oxy_custom_apps_runtime::env_policy::EnvBranchHomes>,
) -> Option<Arc<dyn oxy_surface_core::decision_seam::DecisionModuleHost>> {
    #[cfg(feature = "custom-app-functions")]
    {
        Some(Arc::new(
            crate::custom_apps_functions::decision::DecisionHost::new(
                executor, usage_sink, app_events, env_homes,
            ),
        ))
    }
    #[cfg(not(feature = "custom-app-functions"))]
    {
        let _ = (executor, usage_sink, app_events, env_homes);
        None
    }
}

/// Resolve the function concurrency ceilings and the isolate heap limit at boot.
///
/// Each of these is a `OnceLock` that also PUBLISHES a gauge as a side effect of
/// being resolved. Left to be resolved by first use, each gauge reads 0 until
/// then — and 0 is also what "this limit is disabled" looks like, so over the
/// whole boot-to-first-request window the two are indistinguishable and the
/// saturation ratios divide by zero.
///
/// THE CALLS MUST BE `let` BINDINGS, NOT FIELD EXPRESSIONS. `tracing` evaluates a
/// field's value expression only when the callsite is enabled — the macro wraps
/// the value set in `if enabled { … }`. The default `OXY_LOG_LEVEL` is `warn`, the
/// OTel layer takes events only at <= WARN, and the OTLP log bridge is opt-in — so
/// on a default serve an `info!` is disabled everywhere and anything called inside
/// its field list NEVER RUNS. Prod happened to be covered only because it runs at
/// `info`.
#[cfg(feature = "custom-app-functions")]
pub fn resolve_limits_at_boot() {
    use crate::custom_apps_functions::{limits, runtime};
    let max_concurrency = limits::max_concurrency();
    let max_org_concurrency = limits::max_org_concurrency();
    let max_queued = limits::max_queued();
    let queue_budget_secs = limits::queue_budget().as_secs();
    let heap_limit_bytes = runtime::heap_limit_bytes();
    tracing::info!(
        target: "oxy.custom_app.admission",
        max_concurrency,
        max_org_concurrency,
        max_queued,
        queue_budget_secs,
        heap_limit_bytes = ?heap_limit_bytes,
        "custom-app function limits"
    );
}

/// Without the V8 runtime the ceilings mean nothing.
#[cfg(not(feature = "custom-app-functions"))]
pub fn resolve_limits_at_boot() {}
