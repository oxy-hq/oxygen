//! The boot step that publishes the function limits, and the decision host.
//! The runtime `oxy-app` runs a `/fn` request through is the serve route's
//! (`serve::function_request::Runtime`, custom-apps split B5). Out of the
//! functions crate with custom-apps functions split F3b (K4): the composition
//! root names the runtime's pieces directly, so the surface does not.

use std::sync::Arc;

use oxy_custom_apps_isolate::{decision::DecisionHost, limits, world::WorldHost};
use oxy_custom_apps_runtime::function_host_factory::FunctionHostFactory;

/// Opens decision modules for `oxy-app`'s decision runs
/// (`SurfaceSeams::decision_host`), their loaders reading through the host
/// `factory` builds, as a function's does.
pub(crate) fn decision_host(
    factory: Arc<dyn FunctionHostFactory>,
) -> Arc<dyn oxy_surface_core::decision_seam::DecisionModuleHost> {
    Arc::new(DecisionHost::new(factory))
}

/// Opens Airdynamic world modules on the decision isolate; needs no host factory,
/// for a world module is pure and reads nothing.
pub(crate) fn world_host() -> Arc<dyn oxy_surface_core::airdynamic_seam::WorldModuleHost> {
    Arc::new(WorldHost::new())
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
pub(crate) fn resolve_limits_at_boot() {
    let max_concurrency = limits::max_concurrency();
    let max_org_concurrency = oxy_custom_apps_runtime::function_limits::max_org_concurrency();
    let max_queued = limits::max_queued();
    let queue_budget_secs = oxy_custom_apps_runtime::function_limits::queue_budget().as_secs();
    let heap_limit_bytes = oxy_custom_apps_runtime::isolate_heap::heap_limit_bytes();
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
