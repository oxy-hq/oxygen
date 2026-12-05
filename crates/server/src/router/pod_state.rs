//! The two router states a route's pod is typed by, which [`super::role_router`]
//! mounts through. In `oxy-server` since domain S1-6b (2026-12-03), out of
//! `oxy-surface-core`'s `pods`: both wrap `AppState`, and only the composition
//! root builds them.

use crate::app_state::AppState;

/// The two halves of the split. A route's role is a permission — `IdeState`
/// means "this pod has a working copy, so a handler here may reach for one" —
/// and the compiler enforces it: `WorkspaceManagerWorkingCopy` resolves only from
/// `IdeState`, so a handler that asks for a working copy cannot be mounted on a
/// fleet route (it resolves on [`oxy_shared::fleet_role::IdeRouterState`], which
/// only `IdeState` implements). `AppState` comes from either, so
/// `State<AppState>` handlers are unaffected.
#[derive(Clone)]
pub struct IdeState(pub AppState);

/// The marker the working-copy extractor resolves on (depth E10): it lives in
/// the kernel so that extractor need not name this crate.
impl oxy_shared::fleet_role::IdeRouterState for IdeState {}

#[derive(Clone)]
pub struct FleetState(pub AppState);

impl axum::extract::FromRef<IdeState> for AppState {
    fn from_ref(state: &IdeState) -> Self {
        state.0.clone()
    }
}

impl axum::extract::FromRef<FleetState> for AppState {
    fn from_ref(state: &FleetState) -> Self {
        state.0.clone()
    }
}

/// The compile ports (`AppState::compile_host`) for an extractor that takes
/// them from router state (depth E3), on either role wrapper.
impl axum::extract::FromRef<IdeState> for oxy_compile::CompileHost {
    fn from_ref(state: &IdeState) -> Self {
        state.0.compile_host.clone()
    }
}

impl axum::extract::FromRef<FleetState> for oxy_compile::CompileHost {
    fn from_ref(state: &FleetState) -> Self {
        state.0.compile_host.clone()
    }
}

/// The local-directory DuckDB pool (`AppState::local_duckdb`, depth G5b) on
/// either role wrapper, as for the compile ports above.
impl axum::extract::FromRef<IdeState> for &'static dyn agentic_connector::LocalDuckDb {
    fn from_ref(state: &IdeState) -> Self {
        state.0.local_duckdb
    }
}

impl axum::extract::FromRef<FleetState> for &'static dyn agentic_connector::LocalDuckDb {
    fn from_ref(state: &FleetState) -> Self {
        state.0.local_duckdb
    }
}

/// The authority port on either role wrapper (depth E11), as for the compile
/// ports above.
impl axum::extract::FromRef<IdeState> for std::sync::Arc<dyn oxy_authz::AuthzEnforcer> {
    fn from_ref(state: &IdeState) -> Self {
        state.0.authz.clone()
    }
}

impl axum::extract::FromRef<FleetState> for std::sync::Arc<dyn oxy_authz::AuthzEnforcer> {
    fn from_ref(state: &FleetState) -> Self {
        state.0.authz.clone()
    }
}

/// The platform database port on either role wrapper (domain wave D), for the
/// authorization extractors, as for the authority port above.
impl axum::extract::FromRef<IdeState> for oxy_surface_core::app_state::PlatformDatabase {
    fn from_ref(state: &IdeState) -> Self {
        state.0.platform_db.clone()
    }
}

impl axum::extract::FromRef<FleetState> for oxy_surface_core::app_state::PlatformDatabase {
    fn from_ref(state: &FleetState) -> Self {
        state.0.platform_db.clone()
    }
}
