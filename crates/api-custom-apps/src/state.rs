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
use oxy_surface_core::app_lifecycle::AppLifecycle;

use crate::task_queue::TaskQueueHandle;

/// What the custom-app routes take from router state.
#[derive(Clone)]
pub struct CustomAppsState {
    /// The platform database port the role guards and the console's guard
    /// stack read (`AppState::platform_db`).
    pub platform: PlatformDatabase,
    /// What a publish, a promote and a rollback run their steps through
    /// (domain CA3): required, so a tree without it does not compile.
    pub publisher: Publisher,
    /// Where the custom-app usage facts go and are read back from (the
    /// workspace's Airhouse, domain CA8): required, and set by `oxy-server` to
    /// the one implementation, `AirhouseUsageSink`. A test sets its fake here.
    pub usage_sink: Arc<dyn UsageSink>,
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
    /// The task queue an app's delete enqueues its usage purge on, in the
    /// delete's transaction (ac1f-5): required, and set by `oxy-server` to
    /// its one adapter (`runtime_host::task_queue`).
    pub task_queue: TaskQueueHandle,
}

impl FromRef<CustomAppsState> for PlatformDatabase {
    fn from_ref(state: &CustomAppsState) -> Self {
        state.platform.clone()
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

impl FromRef<CustomAppsState> for TaskQueueHandle {
    fn from_ref(state: &CustomAppsState) -> Self {
        state.task_queue.clone()
    }
}
