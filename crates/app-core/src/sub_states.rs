//! Typed sub-states of the router state (domain S1, fork F4(a)).
//!
//! A surface states which pieces of the router state it needs as one of these
//! (or a surface-local struct of several), never [`crate::AppState`] itself.
//! **Its router is concrete over that state and applies it inside the surface**
//! (decided 2026-12-01), so the handlers' code is generated in the surface
//! crate, not in `oxy-server`:
//!
//! ```ignore
//! pub fn routes(state: RuntimePorts) -> Router {
//!     Router::new() /* handlers take State<RuntimePorts> */ .with_state(state)
//! }
//! ```
//!
//! `oxy-server` builds the value at the mount (`RuntimePorts::from_ref(&app_state)`)
//! and merges the returned router. When no surface names `AppState`, it moves to
//! `oxy-server`, the composition root, which then implements these `FromRef`s
//! (the last S1 PR).
//!
//! Each sub-state groups fields by the job a handler does with them. Each is a
//! copy of `AppState`'s own fields, which are fixed once the router is built,
//! so a handler reads exactly what it read through `State<AppState>`. The ports
//! a single extractor takes on its own are sub-states already, through the
//! `FromRef` impls beside `AppState` (`app_state.rs`): the authority port
//! (`Arc<dyn contracts_authz::AuthzEnforcer>`), the tenancy membership port, the
//! compile ports (`oxy_compile::CompileHost`) and the local DuckDB pool.

use std::sync::Arc;

use axum::extract::FromRef;
use oxy_shared::serve_mode::ServeMode;

use crate::AppState;
use crate::workspace_cache::{SemanticEngineCache, SemanticLayerCache};

/// The host ports a surface builds an
/// `oxy_workspace_runtime::runtime_host::RuntimeHost` from: every
/// `RuntimeHostParts` field except the Airhouse pool ceiling, which comes
/// from the deployment's `BootConfig`, not from router state.
///
/// Its own type here, not `RuntimeHost`, because `oxy-workspace-runtime` sits
/// beside this crate: neither may implement `FromRef<AppState>` for the other's
/// type. Once `AppState` is `oxy-server`'s, that crate may implement
/// `FromRef<AppState> for RuntimeHost` and this bundle can go.
#[derive(Clone)]
pub struct RuntimePorts {
    pub compile_host: oxy_compile::CompileHost,
    pub compile_dispatcher: Arc<dyn agentic_runtime::compile_dispatch::CompileDispatcherFactory>,
    pub monitoring: Arc<dyn oxy_airlayer_compat::MonitoringAdapters>,
    pub compiled_revisions: Arc<dyn oxy_compile::CompiledRevisions>,
    pub workspace_opener: Arc<dyn oxy_config::workspace_source::WorkspaceOpener>,
    pub local_duckdb: &'static dyn agentic_connector::LocalDuckDb,
    pub feature_flags: &'static dyn oxy_shared::feature_flags::FeatureFlags,
    pub metric_usage: &'static dyn oxy_shared::metric_usage::MetricUsage,
}

impl FromRef<AppState> for RuntimePorts {
    fn from_ref(state: &AppState) -> Self {
        Self {
            compile_host: state.compile_host.clone(),
            compile_dispatcher: state.compile_dispatcher.clone(),
            monitoring: state.monitoring.clone(),
            compiled_revisions: state.compiled_revisions.clone(),
            workspace_opener: state.workspace_opener.clone(),
            local_duckdb: state.local_duckdb,
            feature_flags: state.feature_flags,
            metric_usage: state.metric_usage,
        }
    }
}

/// The node's semantic caches: the Layer-1 pre-aggregation refresh-key cache
/// and its renewal threshold (both `None` when no preagg worker runs), and the
/// parsed-layer and compiled-engine caches. What a handler that builds a
/// semantic or analytics context hands it.
#[derive(Clone)]
pub struct SemanticCaches {
    pub preagg_cache:
        Option<Arc<std::sync::RwLock<agentic_semantic::refresh_key_cache::RefreshKeyCache>>>,
    pub preagg_renewal_threshold_secs: Option<u64>,
    pub semantic_layer_cache: Arc<SemanticLayerCache>,
    pub semantic_engine_cache: Arc<SemanticEngineCache>,
}

impl FromRef<AppState> for SemanticCaches {
    fn from_ref(state: &AppState) -> Self {
        Self {
            preagg_cache: state.preagg_cache.clone(),
            preagg_renewal_threshold_secs: state.preagg_renewal_threshold_secs,
            semantic_layer_cache: state.semantic_layer_cache.clone(),
            semantic_engine_cache: state.semantic_engine_cache.clone(),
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

impl FromRef<AppState> for ServeProfile {
    fn from_ref(state: &AppState) -> Self {
        Self {
            enterprise: state.enterprise,
            internal: state.internal,
            mode: state.mode,
            startup_cwd: state.startup_cwd.clone(),
        }
    }
}

/// The observability store, if this node has one. **Read it through
/// [`ObservabilityHandle::store`]**, which resolves per call exactly as
/// [`AppState::observability`] does: the boot-time snapshot if it was set,
/// otherwise whatever the global holds now. A handle built when the router is
/// mounted therefore still sees a store the boot retry registers later.
#[derive(Clone)]
pub struct ObservabilityHandle(Option<Arc<dyn oxy_observability::ObservabilityStore>>);

impl ObservabilityHandle {
    /// The store, resolved per call (see the type).
    pub fn store(&self) -> Option<&Arc<dyn oxy_observability::ObservabilityStore>> {
        self.0
            .as_ref()
            .or_else(|| oxy_observability::global::get_global())
    }
}

impl FromRef<AppState> for ObservabilityHandle {
    fn from_ref(state: &AppState) -> Self {
        Self(state.observability.clone())
    }
}

/// The shared agentic state (runtime, event registry, task router), `None` on
/// a router that runs no agentic surface. A handler that needs it answers 503
/// on `None`, as it did reading `AppState::agentic_state`.
#[derive(Clone)]
pub struct AgenticHandle(pub Option<Arc<agentic_runtime::agentic_state::AgenticState>>);

impl FromRef<AppState> for AgenticHandle {
    fn from_ref(state: &AppState) -> Self {
        Self(state.agentic_state.clone())
    }
}
