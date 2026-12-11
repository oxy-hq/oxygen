//! The surface's router state (domain S1): exactly the pieces of router state
//! its handlers and extractors take, built by `oxy-server` from `AppState` at
//! the mount (`crates/server/src/custom_apps_seams.rs`) and applied inside this
//! crate, so no router here names `AppState`.

use std::sync::Arc;

use axum::extract::FromRef;
use oxy_access::PlatformDatabase;
use oxy_custom_apps::custom_domains::DomainRoutes;
use oxy_custom_apps::publisher::Publisher;
use oxy_custom_apps::usage_airhouse::UsageSink;
use oxy_custom_apps::usage_probe::UsageCounter;
use oxy_custom_apps::verdicts::AppVerdicts;
use oxy_custom_apps_data::ports::OltpChangeStatus;
use oxy_custom_apps_runtime::function_runs::FunctionRuns;
use oxy_shared::domain::tenancy::TenancyMembership;
use oxy_surface_core::app_lifecycle::AppLifecycle;
use oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx;

use crate::admin::apps::data::AppDataStores;
use crate::task_queue::TaskQueueHandle;

/// What the custom-app routes take from router state.
#[derive(Clone)]
pub struct CustomAppsState {
    /// The platform database port the role guards (`OrgAdmin`,
    /// `WorkspaceAdmin`) and the console's guard stack read
    /// (`AppState::platform_db`).
    pub platform: PlatformDatabase,
    /// The kernel's org-membership port the shell context asks
    /// (`AppState::tenancy`).
    pub tenancy: Arc<dyn TenancyMembership>,
    /// The Layer-1 pre-aggregation cache and its renewal threshold, which a
    /// home widget's function compiles `ctx.semantic` through.
    pub preagg: PreaggCacheCtx,
    /// What a publish, a promote and a rollback run their steps through
    /// (domain CA3): required, so a tree without it does not compile.
    pub publisher: Publisher,
    /// Where the custom-app usage facts go and are read back from (the
    /// workspace's Airhouse, domain CA8): required, and set by `oxy-server` to
    /// the one implementation, `AirhouseUsageSink`. A test sets its fake here.
    pub usage_sink: Arc<dyn UsageSink>,
    /// What a webhook delivery and the console's Run now queue a function run
    /// through (custom-apps split B4): required, and set by `oxy-server` to
    /// the function runtime's one adapter, `QueuedFunctionRuns`.
    pub function_runs: Arc<dyn FunctionRuns>,
    /// The publish saga's side of the console's production moves, *Make
    /// Live*, *Unpublish*, rollback and the batches (custom-apps split C10a):
    /// required, and set by `oxy-server` to the one adapter, the publish
    /// group's `app_lifecycle::Lifecycle`, as it hands the partner console.
    pub lifecycle: Arc<dyn AppLifecycle>,
    /// How a custom domain is normalized, routed and forgotten after a write
    /// (custom-apps split C7-prep): the console's domain writes, an app's
    /// delete and workspace move, and the sign-in handoff read it. Required,
    /// and set by `oxy-server` to the one adapter, `HostDispatchDomainRoutes`.
    pub domain_routes: Arc<dyn DomainRoutes>,
    /// What counts a log read against the API token it used (custom-apps
    /// split C7-prep): required, and set by `oxy-server` to the one adapter,
    /// `AuthnUsageCounter`, as the serve route's state is.
    pub usage_counter: Arc<dyn UsageCounter>,
    /// What the console's OLTP change stream routes ask of the relay: a
    /// resync, a queued pass, the store's backlog (custom-apps split C5-prep):
    /// required, and set by `oxy-server` to the one adapter, the `oltp`
    /// group's `oltp_changes::PlatformOltpChangeStatus`.
    pub oltp_status: Arc<dyn OltpChangeStatus>,
    /// Where the console's app-data browser finds an environment's OLTP store,
    /// decided and connected as the function gate does (custom-apps split
    /// C8-prep, in place of the env-branch homes it read since C6-prep):
    /// required, and set by `oxy-server` to the one adapter,
    /// `OltpAppDataStores`, over the function host's `oltp_connection`.
    pub app_data: Arc<dyn AppDataStores>,
    /// The task queue an app's delete enqueues its usage purge on, in the
    /// delete's transaction (ac1f-5): required, and set by `oxy-server` to
    /// its one adapter (`runtime_host::task_queue`).
    pub task_queue: TaskQueueHandle,
    /// What the launcher's app cards ask for their `verdict`
    /// (`?verdict=true`, custom-apps split C11 prep): required, and set by
    /// `oxy-server` to the one adapter, `ConsoleAppVerdicts`, over the
    /// console's own evaluator (`admin::apps::verdict::verdicts_for`), whose
    /// cache and evaluation cap are process-wide and so have one owner.
    pub verdicts: Arc<dyn AppVerdicts>,
}

impl FromRef<CustomAppsState> for PlatformDatabase {
    fn from_ref(state: &CustomAppsState) -> Self {
        state.platform.clone()
    }
}

impl FromRef<CustomAppsState> for Arc<dyn TenancyMembership> {
    fn from_ref(state: &CustomAppsState) -> Self {
        state.tenancy.clone()
    }
}

impl FromRef<CustomAppsState> for PreaggCacheCtx {
    fn from_ref(state: &CustomAppsState) -> Self {
        state.preagg.clone()
    }
}

impl FromRef<CustomAppsState> for Publisher {
    fn from_ref(state: &CustomAppsState) -> Self {
        state.publisher.clone()
    }
}

impl FromRef<CustomAppsState> for Arc<dyn UsageSink> {
    fn from_ref(state: &CustomAppsState) -> Self {
        state.usage_sink.clone()
    }
}

impl FromRef<CustomAppsState> for Arc<dyn FunctionRuns> {
    fn from_ref(state: &CustomAppsState) -> Self {
        state.function_runs.clone()
    }
}

impl FromRef<CustomAppsState> for Arc<dyn AppLifecycle> {
    fn from_ref(state: &CustomAppsState) -> Self {
        state.lifecycle.clone()
    }
}

impl FromRef<CustomAppsState> for Arc<dyn DomainRoutes> {
    fn from_ref(state: &CustomAppsState) -> Self {
        state.domain_routes.clone()
    }
}

impl FromRef<CustomAppsState> for Arc<dyn UsageCounter> {
    fn from_ref(state: &CustomAppsState) -> Self {
        state.usage_counter.clone()
    }
}

impl FromRef<CustomAppsState> for Arc<dyn OltpChangeStatus> {
    fn from_ref(state: &CustomAppsState) -> Self {
        state.oltp_status.clone()
    }
}

impl FromRef<CustomAppsState> for Arc<dyn AppDataStores> {
    fn from_ref(state: &CustomAppsState) -> Self {
        state.app_data.clone()
    }
}

impl FromRef<CustomAppsState> for TaskQueueHandle {
    fn from_ref(state: &CustomAppsState) -> Self {
        state.task_queue.clone()
    }
}

impl FromRef<CustomAppsState> for Arc<dyn AppVerdicts> {
    fn from_ref(state: &CustomAppsState) -> Self {
        state.verdicts.clone()
    }
}
