//! The surface's router state (domain S1): exactly the pieces of router state
//! its handlers and extractors take, built by `oxy-server` from `AppState` at
//! the mount (`crates/server/src/state_seams.rs`) and applied inside this
//! crate, so no router here names `AppState`.

use std::sync::Arc;

use axum::extract::FromRef;
use oxy_app_core::sub_states::{RuntimePorts, SemanticCaches, ServeProfile};
use oxy_shared::domain::tenancy::TenancyMembership;
use oxy_workspace_runtime::runtime_host::{CompileHost, LocalDuckDb};

/// What the world-model routes take from router state.
#[derive(Clone)]
pub struct WorldModelState {
    /// The host ports: the compile ports `ScanInputs` resolves the IDE scan
    /// root through, the local DuckDB pool `WithLocalDuckDb` and the
    /// customer-app twins hand the executor, and the rest of the
    /// `RuntimeHost` the twins open the semantic boundary over.
    pub runtime: RuntimePorts,
    /// The Layer-1 pre-aggregation cache and its renewal threshold, which the
    /// customer-app cohort hands its executor.
    pub caches: SemanticCaches,
    /// The kernel's org-membership port the viewer's reach is asked through
    /// (`AppState::tenancy`).
    pub tenancy: Arc<dyn TenancyMembership>,
    /// How this process was started: the Toast webhook accepts an unsigned
    /// delivery in local mode only.
    pub profile: ServeProfile,
}

impl FromRef<WorldModelState> for CompileHost {
    fn from_ref(state: &WorldModelState) -> Self {
        state.runtime.compile_host.clone()
    }
}

impl FromRef<WorldModelState> for &'static dyn LocalDuckDb {
    fn from_ref(state: &WorldModelState) -> Self {
        state.runtime.local_duckdb
    }
}

impl FromRef<WorldModelState> for ServeProfile {
    fn from_ref(state: &WorldModelState) -> Self {
        state.profile.clone()
    }
}
