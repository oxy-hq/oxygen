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

use std::sync::Arc;

use agentic_runtime::agentic_state::AgenticState;
use axum::extract::FromRef;

/// What the semantic explorer, the SQL execute, the revision reads and the
/// pre-aggregation status and rebuild take from router state.
#[derive(Clone)]
pub struct SemanticState {
    /// What the SQL and semantic executes, the scan resolution (and the
    /// compile a miss asks for) and the rollup reads go through (domain S3-3;
    /// `oxy-server`'s adapters over the workspace runtime).
    pub ports: crate::ports::SemanticPorts,
    /// The shared agentic state a pre-aggregation rebuild enqueues its
    /// `preagg_cycle` run through (`AppState::agentic_state`). `None` on a
    /// router that runs no agentic surface (the internal API router), where
    /// the rebuild answers 503, as it did reading `AppState`.
    pub agentic: Option<Arc<AgenticState>>,
}

impl FromRef<SemanticState> for crate::ports::SemanticPorts {
    fn from_ref(state: &SemanticState) -> Self {
        state.ports.clone()
    }
}

impl FromRef<SemanticState> for Option<Arc<AgenticState>> {
    fn from_ref(state: &SemanticState) -> Self {
        state.agentic.clone()
    }
}
