//! `AppState` — the shared Axum application state of the API trees.
//!
//! `oxy-server`'s since domain S1-6c (2026-12-04): every surface's router is
//! concrete over its own state and applies it inside the surface, so only the
//! composition root builds an `AppState` and copies the surfaces' states out
//! of it (`state_seams`, `driver_seams`). It lived in `oxy-app-core` from
//! decompose R0 until then, so every surface could name it. The sub-state
//! types (`oxy_app_core::sub_states`) and the platform database alias
//! (`oxy_app_core::app_state::PlatformDatabase`) stay there; their
//! `FromRef<AppState>` impls are here, beside the type.

use axum::extract::FromRef;
use oxy_app_core::app_state::PlatformDatabase;
use oxy_app_core::sub_states::{RuntimePorts, SemanticCaches, ServeProfile};
use oxy_app_core::workspace_cache::{SemanticEngineCache, SemanticLayerCache};
use oxy_shared::serve_mode::ServeMode;

#[derive(Clone)]
pub struct AppState {
    pub enterprise: bool,
    pub internal: bool,
    pub mode: ServeMode,
    /// Snapshot of the global store taken when the router is built. **Read it
    /// through [`AppState::observability`], not directly**: a pod that booted
    /// while ClickHouse was unavailable gets its store later, from the
    /// background retry in `observability_boot`, and only the global sees it.
    pub observability: Option<std::sync::Arc<dyn oxy_observability::ObservabilityStore>>,
    /// The server's working directory at startup. In local mode, used as the
    /// target for `POST /{workspace_id}/setup/*`. In cloud/internal mode,
    /// unused — populated with `PathBuf::new()`.
    pub startup_cwd: std::path::PathBuf,
    /// Shared Layer-1 preagg refresh-key cache. Set when a background preagg
    /// worker is running (i.e. `startup_cwd` is non-empty). `None` in the
    /// internal API router and when no workspace path is configured.
    pub preagg_cache: Option<
        std::sync::Arc<
            std::sync::RwLock<oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache>,
        >,
    >,
    /// Renewal threshold (seconds) for the preagg refresh-key cache.
    /// Mirrors the worker's `pre_aggregations.refresh_worker.renewal_threshold`
    /// so the query read-path uses the operator-configured value, not a
    /// hardcoded default. `None` when no worker is running.
    pub preagg_renewal_threshold_secs: Option<u64>,
    /// Shared agentic state — runtime, event registry,
    /// task router. Populated for the main API router so custom-app
    /// endpoints (useAsk, useProcedureRun, useAgentRun) can reach the
    /// pipeline. `None` for the internal API router (no agentic
    /// surface needed there). Handlers should 503 when this is
    /// `None` rather than panic.
    pub agentic_state: Option<std::sync::Arc<agentic_runtime::agentic_state::AgenticState>>,
    /// Shared per-workspace semantic model cache. Avoids re-reading and
    /// re-parsing all `.view.yml`/`.topic.yml` files on every request.
    /// Keyed by workspace UUID; TTL of 60 s with explicit invalidation on
    /// semantic file writes.
    pub semantic_layer_cache: std::sync::Arc<SemanticLayerCache>,
    /// Compiled SemanticEngine cache (join graph + evaluator).
    /// Avoids rebuilding the engine on every compilation request.
    pub semantic_engine_cache: std::sync::Arc<SemanticEngineCache>,
    /// The authorization enforcement driver port (`contracts_authz::AuthzEnforcer`),
    /// for a domain that enforces without depending on `oxy-server-authz`. The host
    /// builds it with `oxy_server_authz::enforcer()` and hands it in (a required
    /// argument of [`bare_app_state`], a required field otherwise); every
    /// implementation answers exactly what the `oxy-server-authz` functions of the
    /// same names answer. Named directly since depth D5, when this crate stopped
    /// depending on `oxy-server-authz`.
    pub authz: std::sync::Arc<dyn contracts_authz::AuthzEnforcer>,
    /// The compile ports (`oxy_compile::CompileHost`): how a request that
    /// found nothing compiled asks for a lazy compile. The host builds it with
    /// `oxy_compile_runtime::reconcile::enqueue::compile_host()` and hands it in
    /// (a required argument of [`bare_app_state`], a required field otherwise).
    /// The API crates read it and pass it to the workspace runtime, which never
    /// reads `AppState` for it (depth E3; E11 takes the runtime off this crate).
    pub compile_host: oxy_compile::CompileHost,
    /// What runs a `TaskSpec::Compile` a context built here drives
    /// (`agentic_runtime::compile_dispatch`). Required like `compile_host`;
    /// the host wires its implementation, and the API crates hand it to the
    /// workspace runtime with the compile ports.
    pub compile_dispatcher:
        std::sync::Arc<dyn agentic_runtime::compile_dispatch::CompileDispatcherFactory>,
    /// The metric-monitoring ports (`oxy_airlayer_compat::MonitoringAdapters`):
    /// the anomaly store and the scheduled scan a context built here hands out.
    /// Required like the compile ports; the host wires
    /// `oxy_metric_monitoring::OxyMonitoring`, and the API crates hand it to
    /// the workspace runtime's `RuntimeHost` (depth E9d).
    pub monitoring: std::sync::Arc<dyn oxy_airlayer_compat::MonitoringAdapters>,
    /// The compiled-revision resolver (`oxy_compile::CompiledRevisions`):
    /// which compiled revision a context built here reads. Required like the
    /// compile ports; the host wires [`compiled_revisions`], and
    /// the API crates hand it to the workspace runtime's `RuntimeHost`, which no
    /// longer names `compiled_reader` (depth E10).
    pub compiled_revisions: std::sync::Arc<dyn oxy_compile::CompiledRevisions>,
    /// What opens a workspace where a surface holds none yet
    /// (`oxy_config::workspace_source::WorkspaceOpener`), which every
    /// `RuntimeHost` an API crate builds carries (depth G5b). Required like the
    /// compile ports; the host wires `oxy`'s `OxyWorkspaceOpener`
    /// (`crates/server/src/workspace_ports.rs`).
    pub workspace_opener: std::sync::Arc<dyn oxy_config::workspace_source::WorkspaceOpener>,
    /// The process's local-directory DuckDB pool
    /// (`agentic_connector::LocalDuckDb`, depth G5b): what a `Local` DuckDB
    /// database connects through, both in the `RuntimeHost`s the API crates
    /// build and in the connects they make without one. Required like the
    /// compile ports; the host wires its adapter over `oxy`'s pool
    /// (`crates/server/src/workspace_ports.rs`). `'static`: the pool is the
    /// process's, and the connect policies that carry it stay `Copy`.
    pub local_duckdb: &'static dyn agentic_connector::LocalDuckDb,
    /// The feature-flags port (`oxy_shared::feature_flags::FeatureFlags`,
    /// domain K7), which every `RuntimeHost` an API crate builds carries.
    /// Required like the other ports; the host wires `oxy-feature-flags`'
    /// adapter (`crates/server/src/workspace_ports.rs`).
    pub feature_flags: &'static dyn oxy_shared::feature_flags::FeatureFlags,
    /// The metric-usage port (`oxy_shared::metric_usage::MetricUsage`, domain
    /// S3 B1), which every `RuntimeHost` an API crate builds carries: where an
    /// analytics run records its measures and dimensions. Required like the
    /// other ports; the host wires `oxy-observability`'s adapter
    /// (`crates/server/src/workspace_ports.rs`).
    pub metric_usage: &'static dyn oxy_shared::metric_usage::MetricUsage,
    /// The tenancy membership port (`oxy_shared::domain::tenancy`, domain K6):
    /// what a domain asks "is this person in this org, and as what" through,
    /// instead of reading `org_members` itself. Required like the compile
    /// ports; the host wires `oxy-tenancy`'s adapter over the process pool
    /// (`crates/server/src/workspace_ports.rs`).
    pub tenancy: std::sync::Arc<dyn oxy_shared::domain::tenancy::TenancyMembership>,
    /// The platform database port (domain wave D, S4): what every authorization
    /// guard, middleware and extractor opens the platform database through,
    /// taken from router state (`FromRef`) or handed to `from_fn_with_state`.
    /// Required like the other ports; the host wires `oxy_platform::ProcessPlatformDb`
    /// (`crates/server/src/workspace_ports.rs`).
    pub platform_db: PlatformDatabase,
}

/// The platform database port for the authorization extractors, which take it
/// from router state (`oxy_server_authz::role_guards`, domain wave D).
impl FromRef<AppState> for PlatformDatabase {
    fn from_ref(state: &AppState) -> Self {
        state.platform_db.clone()
    }
}

/// The compile ports for an extractor that takes them from router state
/// (`oxy::adapters::workspace::extract::ScanInputs`).
impl FromRef<AppState> for oxy_compile::CompileHost {
    fn from_ref(state: &AppState) -> Self {
        state.compile_host.clone()
    }
}

/// The local-directory DuckDB pool for an extractor that takes it from router
/// state (`oxy_workspace_request::WithState`, depth
/// G5b).
impl FromRef<AppState> for &'static dyn agentic_connector::LocalDuckDb {
    fn from_ref(state: &AppState) -> Self {
        state.local_duckdb
    }
}

/// The authority port for an extractor that takes it from router state
/// (`oxy_workspace_request::FactoryAccess`, depth E11).
impl FromRef<AppState> for std::sync::Arc<dyn contracts_authz::AuthzEnforcer> {
    fn from_ref(state: &AppState) -> Self {
        state.authz.clone()
    }
}

impl AppState {
    /// The observability store, resolved per call: the boot-time snapshot if it
    /// was set, otherwise whatever the global holds now. The fallback is what
    /// lets a store opened late by the background retry reach the API handlers
    /// and `/api/auth/config` without a pod restart.
    pub fn observability(
        &self,
    ) -> Option<&std::sync::Arc<dyn oxy_observability::ObservabilityStore>> {
        self.observability
            .as_ref()
            .or_else(|| oxy_observability::global::get_global())
    }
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

/// The seven values `workspace_middleware` reads, from `state` (in
/// `crate::workspace_request_state` as `from_app_state` until domain S1-6c).
pub fn workspace_request_state(
    state: &AppState,
) -> oxy_workspace_runtime::request::workspace_context::WorkspaceRequestState {
    use oxy_workspace_runtime::request::workspace_context::WorkspaceRequestState;
    WorkspaceRequestState {
        authz: state.authz.clone(),
        platform_db: state.platform_db.clone(),
        agentic_db: state
            .agentic_state
            .as_ref()
            .map(|s| std::sync::Arc::new(s.db.clone())),
        preagg_cache: state.preagg_cache.clone(),
        preagg_renewal_threshold_secs: state.preagg_renewal_threshold_secs,
        semantic_layer_cache: state.semantic_layer_cache.clone(),
        semantic_engine_cache: state.semantic_engine_cache.clone(),
    }
}

/// The host ports a [`bare_app_state`] carries, by name (depth G5b). A struct
/// because the ports outgrew the parameter limit; every field is required, so
/// a site that leaves one out does not compile. There is no `Default`.
pub struct BareAppStateParts {
    pub authz: std::sync::Arc<dyn contracts_authz::AuthzEnforcer>,
    pub compile_host: oxy_compile::CompileHost,
    pub compile_dispatcher:
        std::sync::Arc<dyn agentic_runtime::compile_dispatch::CompileDispatcherFactory>,
    pub monitoring: std::sync::Arc<dyn oxy_airlayer_compat::MonitoringAdapters>,
    pub compiled_revisions: std::sync::Arc<dyn oxy_compile::CompiledRevisions>,
    pub workspace_opener: std::sync::Arc<dyn oxy_config::workspace_source::WorkspaceOpener>,
    pub local_duckdb: &'static dyn agentic_connector::LocalDuckDb,
    pub feature_flags: &'static dyn oxy_shared::feature_flags::FeatureFlags,
    pub metric_usage: &'static dyn oxy_shared::metric_usage::MetricUsage,
    pub tenancy: std::sync::Arc<dyn oxy_shared::domain::tenancy::TenancyMembership>,
    pub platform_db: PlatformDatabase,
}

/// An `AppState` carrying nothing but its caches. The router needs a state value
/// to finish each route's handlers with, and a test that mounts one handler
/// needs the same — the semantic caches are `pub(crate)`, so it cannot build one
/// itself. Down from `oxy-app`'s `server::router` (decompose R0, 2026-11-23),
/// which re-exports it.
pub fn bare_app_state(parts: BareAppStateParts) -> AppState {
    let BareAppStateParts {
        authz,
        compile_host,
        compile_dispatcher,
        monitoring,
        compiled_revisions,
        workspace_opener,
        local_duckdb,
        feature_flags,
        metric_usage,
        tenancy,
        platform_db,
    } = parts;
    AppState {
        enterprise: false,
        internal: false,
        mode: ServeMode::Cloud,
        observability: None,
        startup_cwd: std::path::PathBuf::new(),
        preagg_cache: None,
        preagg_renewal_threshold_secs: None,
        agentic_state: None,
        semantic_layer_cache: oxy_app_core::workspace_cache::new_semantic_layer_cache(),
        semantic_engine_cache: oxy_app_core::workspace_cache::new_semantic_engine_cache(),
        authz,
        compile_host,
        compile_dispatcher,
        monitoring,
        compiled_revisions,
        workspace_opener,
        local_duckdb,
        feature_flags,
        metric_usage,
        tenancy,
        platform_db,
    }
}

#[cfg(test)]
mod tests {
    use oxy_observability::backends::clickhouse::ClickHouseObservabilityStorage;

    use super::*;

    /// Review finding on oxygen-internal#3183: a store registered after the
    /// router was built (by the boot retry) must still reach handlers that read
    /// `AppState`. Before the accessor, the boot-time `None` stuck for the life
    /// of the process and the Traces console stayed disabled until a restart.
    ///
    /// Sets the process-wide global, which is first-wins. (In `oxy-app-core`'s
    /// test binary until domain S1-6c, where nothing else read or set it.)
    #[test]
    fn falls_back_to_a_store_registered_after_the_state_was_built() {
        let state = AppState {
            enterprise: false,
            internal: false,
            mode: ServeMode::Cloud,
            observability: None,
            startup_cwd: std::path::PathBuf::new(),
            preagg_cache: None,
            preagg_renewal_threshold_secs: None,
            agentic_state: None,
            semantic_layer_cache: oxy_app_core::workspace_cache::new_semantic_layer_cache(),
            semantic_engine_cache: oxy_app_core::workspace_cache::new_semantic_engine_cache(),
            authz: oxy_server_authz::enforcer(),
            compile_host: oxy_compile_runtime::reconcile::enqueue::compile_host(),
            compile_dispatcher: crate::runtime_host::compile_dispatcher(),
            monitoring: crate::runtime_host::monitoring(),
            compiled_revisions: oxy_app_core::app_state::compiled_revisions(),
            workspace_opener: crate::workspace_ports::workspace_opener(),
            local_duckdb: crate::workspace_ports::local_duckdb(),
            feature_flags: crate::workspace_ports::feature_flags(),
            metric_usage: crate::workspace_ports::metric_usage(),
            tenancy: crate::workspace_ports::tenancy_membership(),
            platform_db: crate::workspace_ports::platform_db(),
        };
        // Construction does no I/O, so an unroutable URL is fine.
        let store = ClickHouseObservabilityStorage::new(
            "http://127.0.0.1:9",
            "default",
            "",
            "observability",
        )
        .unwrap();

        oxy_observability::global::set_global(std::sync::Arc::new(store));

        assert!(state.observability().is_some());
    }
}
