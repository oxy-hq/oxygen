//! The surface's router state (domain S1): exactly what its handlers and
//! extractors take from router state, built by `oxy-server` from `AppState` at
//! the mount (`state_seams`) and applied inside this crate, so no router here
//! names `AppState`.
//!
//! The semantic caches (the parsed layer, the compiled engine and the Layer-1
//! preagg refresh-key cache) are not here: the workspace middleware attaches
//! them to the request (`SemanticLayerCacheCtx`, `SemanticEngineCacheCtx`,
//! `PreaggCacheCtx`), keyed on the workspace, and the handlers read them from
//! there as before.

use axum::extract::FromRef;
use oxy_app_core::sub_states::AgenticHandle;
use oxy_workspace_runtime::runtime_host::{CompileHost, LocalDuckDb};

/// What the semantic explorer, the SQL execute, the revision reads and the
/// pre-aggregation status and rebuild take from router state.
#[derive(Clone)]
pub struct SemanticState {
    /// The compile ports `ScanInputs` resolves the scan root through
    /// (`AppState::compile_host`).
    pub compile_host: CompileHost,
    /// The local-directory DuckDB pool `WithLocalDuckDb` hands the SQL and
    /// semantic executes (`AppState::local_duckdb`).
    pub local_duckdb: &'static dyn LocalDuckDb,
    /// The shared agentic state a pre-aggregation rebuild enqueues its
    /// `preagg_cycle` run through (`AppState::agentic_state`). `None` on a
    /// router that runs no agentic surface (the internal API router), where
    /// the rebuild answers 503, as it did reading `AppState`.
    pub agentic: AgenticHandle,
}

impl FromRef<SemanticState> for CompileHost {
    fn from_ref(state: &SemanticState) -> Self {
        state.compile_host.clone()
    }
}

impl FromRef<SemanticState> for &'static dyn LocalDuckDb {
    fn from_ref(state: &SemanticState) -> Self {
        state.local_duckdb
    }
}

impl FromRef<SemanticState> for AgenticHandle {
    fn from_ref(state: &SemanticState) -> Self {
        state.agentic.clone()
    }
}
