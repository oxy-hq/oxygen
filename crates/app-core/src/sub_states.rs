//! Typed sub-states of the router state (domain S1, fork F4(a)).
//!
//! A surface states which pieces of the router state it needs as one of these
//! (or a surface-local struct of several), never `AppState` itself.
//! **Its router is concrete over that state and applies it inside the surface**
//! (decided 2026-12-01), so the handlers' code is generated in the surface
//! crate, not in `oxy-server`:
//!
//! ```ignore
//! pub fn routes(state: SemanticCaches) -> Router {
//!     Router::new() /* handlers take State<SemanticCaches> */ .with_state(state)
//! }
//! ```
//!
//! `oxy-server` builds the value at the mount (`SemanticCaches::from_ref(&app_state)`)
//! and merges the returned router. `AppState` is `oxy-server`'s since domain
//! S1-6c (2026-12-04), and so are these types' `FromRef<AppState>` impls,
//! beside it (`crates/server/src/app_state.rs`).
//!
//! Each sub-state groups fields by the job a handler does with them. Each is a
//! copy of `AppState`'s own fields, which are fixed once the router is built,
//! so a handler reads exactly what it read through `State<AppState>`. The ports
//! a single extractor takes on its own are sub-states already, through the
//! `FromRef` impls beside `AppState` (oxy-server's `app_state.rs`): the authority port
//! (`Arc<dyn contracts_authz::AuthzEnforcer>`), the tenancy membership port, the
//! compile ports (`oxy_compile::CompileHost`) and the local DuckDB pool. The
//! workspace runtime's host is no sub-state: `oxy-server` builds a
//! `RuntimeHost` for the surfaces that take one (`surface_contexts::host_of`;
//! the `RuntimePorts` bundle that copied its ports here went in domain S2-h2).

use std::sync::Arc;

use oxy_shared::serve_mode::ServeMode;

use crate::workspace_cache::{SemanticEngineCache, SemanticLayerCache};

/// The node's semantic caches: the Layer-1 pre-aggregation refresh-key cache
/// and its renewal threshold (both `None` when no preagg worker runs), and the
/// parsed-layer and compiled-engine caches. What a handler that builds a
/// semantic or analytics context hands it.
#[derive(Clone)]
pub struct SemanticCaches {
    pub preagg_cache: Option<
        Arc<std::sync::RwLock<oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache>>,
    >,
    pub preagg_renewal_threshold_secs: Option<u64>,
    pub semantic_layer_cache: Arc<SemanticLayerCache>,
    pub semantic_engine_cache: Arc<SemanticEngineCache>,
}

impl SemanticCaches {
    /// No preagg worker and fresh parsed-layer and compiled-engine caches: what
    /// `bare_app_state` carries, for a test that builds a surface's state
    /// without an `AppState` (domain S1-6c).
    pub fn fresh() -> Self {
        Self {
            preagg_cache: None,
            preagg_renewal_threshold_secs: None,
            semantic_layer_cache: crate::workspace_cache::new_semantic_layer_cache(),
            semantic_engine_cache: crate::workspace_cache::new_semantic_engine_cache(),
        }
    }
}

/// How this process was started: the serve mode, the enterprise and internal
/// flags, and the working directory at startup (local setup only; empty in
/// cloud). What a handler that answers differently per deployment reads.
#[derive(Clone)]
pub struct ServeProfile {
    pub enterprise: bool,
    pub internal: bool,
    pub mode: ServeMode,
    pub startup_cwd: std::path::PathBuf,
}

impl ServeProfile {
    /// A cloud process with neither flag and no startup directory: the
    /// profile `bare_app_state` carries, for a test that builds a surface's
    /// state without an `AppState` (domain S1-6c).
    pub fn cloud() -> Self {
        Self {
            enterprise: false,
            internal: false,
            mode: ServeMode::Cloud,
            startup_cwd: std::path::PathBuf::new(),
        }
    }
}
