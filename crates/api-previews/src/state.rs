//! The surface's router state (domain S1): exactly the ports its handlers and
//! extractors take, built by `oxy-server` from `AppState` at the mount and
//! applied inside this crate, so no router here names `AppState`.

use axum::extract::FromRef;
use oxy_compile::CompileHost;
use oxy_server_authz::PlatformDatabase;

/// What the previews routes and the staging compile take from router state.
#[derive(Clone)]
pub struct PreviewsState {
    /// The compile ports create, refresh and the staging compile queue through
    /// (`AppState::compile_host`).
    pub compile_host: CompileHost,
    /// The platform database port `WorkspacePreviewer` and `CompileChecker`
    /// read the caller's facts through (`AppState::platform_db`).
    pub platform: PlatformDatabase,
}

impl FromRef<PreviewsState> for CompileHost {
    fn from_ref(state: &PreviewsState) -> Self {
        state.compile_host.clone()
    }
}

impl FromRef<PreviewsState> for PlatformDatabase {
    fn from_ref(state: &PreviewsState) -> Self {
        state.platform.clone()
    }
}
