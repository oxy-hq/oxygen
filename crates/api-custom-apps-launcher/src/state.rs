//! The surface's router state (domain S1): exactly the pieces of router state
//! its handlers and extractors take, built by `oxy-server` from `AppState` at
//! the mount (`custom_apps_launcher_state`, `crates/server/src/custom_apps_seams.rs`)
//! and applied inside this crate, so no router here names `AppState`.

use std::sync::Arc;

use axum::extract::FromRef;
use oxy_access::PlatformDatabase;
use oxy_custom_apps::usage_airhouse::UsageSink;
use oxy_custom_apps::verdicts::AppVerdicts;
use oxy_shared::domain::tenancy::TenancyMembership;
use oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx;

/// What the launcher's routes take from router state.
#[derive(Clone)]
pub struct LauncherState {
    /// The platform database port the org home's role guard (`OrgAdmin`) and
    /// `org_middleware` read (`AppState::platform_db`).
    pub platform: PlatformDatabase,
    /// The kernel's org-membership port the shell context asks
    /// (`AppState::tenancy`).
    pub tenancy: Arc<dyn TenancyMembership>,
    /// The Layer-1 pre-aggregation cache and its renewal threshold, which a
    /// home widget's function compiles `ctx.semantic` through.
    pub preagg: PreaggCacheCtx,
    /// Where the bundle SDK's events go (the workspace's Airhouse, domain
    /// CA8): required, and set by `oxy-server` to the one implementation,
    /// `AirhouseUsageSink`.
    pub usage_sink: Arc<dyn UsageSink>,
    /// What the launcher's app cards ask for their `verdict` (`?verdict=true`):
    /// required, and set by `oxy-server` to the one adapter,
    /// `ConsoleAppVerdicts`, over the console's evaluator, whose cache and
    /// evaluation cap are process-wide and so have one owner (custom-apps
    /// split C11 prep).
    pub verdicts: Arc<dyn AppVerdicts>,
}

impl FromRef<LauncherState> for PlatformDatabase {
    fn from_ref(state: &LauncherState) -> Self {
        state.platform.clone()
    }
}

impl FromRef<LauncherState> for Arc<dyn TenancyMembership> {
    fn from_ref(state: &LauncherState) -> Self {
        state.tenancy.clone()
    }
}

impl FromRef<LauncherState> for PreaggCacheCtx {
    fn from_ref(state: &LauncherState) -> Self {
        state.preagg.clone()
    }
}

impl FromRef<LauncherState> for Arc<dyn UsageSink> {
    fn from_ref(state: &LauncherState) -> Self {
        state.usage_sink.clone()
    }
}

impl FromRef<LauncherState> for Arc<dyn AppVerdicts> {
    fn from_ref(state: &LauncherState) -> Self {
        state.verdicts.clone()
    }
}
