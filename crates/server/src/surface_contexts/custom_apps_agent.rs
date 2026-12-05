//! `oxy-api-custom-apps-agent`'s data-plane port
//! ([`oxy_api_custom_apps_agent::ports::AgentWorkspaces`]) over the workspace
//! runtime: the semantic boundary the metric-tree twins enter by
//! (`semantic_boundary`), the gated caller's project context `/query` and
//! `/semantic-query` run on (`GatedCallerExt::build_project_context`), the
//! rollup short-circuit (`preagg_context`), the project-scoped result cache
//! (`result_cache`), the string-literal rule (`string_literal`), the lazy
//! compile (`RuntimeHost::compile`), and the ask's and the automation run's
//! caller and requester contexts (`build_caller_context`,
//! `queued_analytics::requester::requester_platform`).
//!
//! The caller it opens for is the gate's answer (`app.gated()`): a
//! `GatedCaller` has one constructor, the gate's.
//!
//! Standalone (it names no sibling module), so a test can `#[path]`-include
//! it to build a surface state over the real port.

use std::sync::Arc;

use agentic_connector::{DatabaseConnector, StringLiteral};
use agentic_runtime::platform::PlatformContext;
use axum::response::Response;
use oxy_airlayer_compat::query::compile::PreaggContext;
use oxy_airlayer_compat::query::rollup_freshness::RollupFreshness;
use oxy_api_custom_apps_agent::ports::{
    AgentBoundary, AgentContext, AgentWorkspaces, Bytes, Flight, FlightGuard, GatedCaller,
    RefreshKeys,
};
use oxy_authz::WorkspaceRole;
use oxy_config::model::DatabaseType;
use oxy_config::scan_dir::ScanDir;
use oxy_config::workspace_source::WorkspaceSource;
use oxy_shared::errors::OxyError;
use oxy_workspace_runtime::custom_apps_gates::GatedCallerExt;
use oxy_workspace_runtime::metric_tree_runner::OxyMetricTreeRunner;
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use oxy_workspace_runtime::semantic_boundary::{self, SemanticBoundary, open_semantic_boundary};
use uuid::Uuid;

/// [`AgentWorkspaces`] over the workspace runtime.
pub struct AgentWorkspacesAdapter {
    host: RuntimeHost,
}

impl AgentWorkspacesAdapter {
    /// The port over the runtime host the contexts are built with.
    pub fn port(host: RuntimeHost) -> Arc<dyn AgentWorkspaces> {
        Arc::new(Self { host })
    }
}

/// One opened boundary.
struct Boundary(SemanticBoundary);

impl AgentBoundary for Boundary {
    fn source(&self) -> Arc<dyn WorkspaceSource> {
        self.0.proj_ctx.workspace_manager().into_read_only()
    }

    fn scan(&self) -> ScanDir {
        self.0.scan.clone()
    }

    fn user_id(&self) -> Uuid {
        self.0.user_id
    }

    fn project_id(&self) -> Uuid {
        self.0.project_id()
    }

    fn databases(&self) -> Vec<oxy_airlayer_compat::DatabaseConfig> {
        OxyMetricTreeRunner::list_databases_sync(self.0.proj_ctx.workspace_manager())
    }

    fn cache_lookup(&self, ns: &'static str, key: &str, refresh: bool) -> Option<Response> {
        semantic_boundary::cache_lookup(&self.0, ns, key, refresh)
    }

    fn cache_store(&self, ns: &'static str, key: &str, body: Vec<u8>) -> Response {
        semantic_boundary::cache_store_bytes(&self.0, ns, key, body)
    }
}

/// One caller's project context.
struct Context(Arc<OxyProjectContext>);

impl Context {
    fn boxed(context: OxyProjectContext) -> Box<dyn AgentContext> {
        Box::new(Self(Arc::new(context)))
    }
}

#[async_trait::async_trait]
impl AgentContext for Context {
    fn source(&self) -> Arc<dyn WorkspaceSource> {
        self.0.workspace_manager().into_read_only()
    }

    fn working_copy_scan(&self) -> ScanDir {
        ScanDir::Real(self.0.workspace_manager().semantics_scan_path())
    }

    async fn connector(&self, database: &str) -> Result<Arc<dyn DatabaseConnector>, OxyError> {
        self.0.build_connector_for(database).await
    }

    fn platform(&self) -> Arc<dyn PlatformContext> {
        self.0.clone()
    }

    fn subject(&self) -> Option<Uuid> {
        self.0.subject()
    }

    fn role(&self) -> Option<WorkspaceRole> {
        self.0.role()
    }
}

#[async_trait::async_trait]
impl AgentWorkspaces for AgentWorkspacesAdapter {
    async fn open_boundary(
        &self,
        caller: GatedCaller<'_>,
    ) -> Result<Box<dyn AgentBoundary>, Response> {
        let boundary = open_semantic_boundary(caller, &self.host).await?;
        Ok(Box::new(Boundary(boundary)))
    }

    async fn load_layer(
        &self,
        scan: ScanDir,
    ) -> Result<oxy_airlayer_compat::SemanticLayer, Response> {
        semantic_boundary::load_layer(scan).await
    }

    async fn context(&self, caller: GatedCaller<'_>) -> Result<Box<dyn AgentContext>, Response> {
        let context = caller.build_project_context(&self.host).await?;
        Ok(Context::boxed(context))
    }

    async fn caller_context(
        &self,
        workspace: &entity::workspaces::Model,
        user_id: Uuid,
        staging_pin: Option<Uuid>,
    ) -> Result<Box<dyn AgentContext>, Response> {
        let context = oxy_workspace_runtime::custom_apps_gates::build_caller_context(
            workspace,
            user_id,
            workspace.id,
            staging_pin,
            &self.host,
        )
        .await?;
        Ok(Context::boxed(context))
    }

    async fn requester_context(
        &self,
        db: &sea_orm::DatabaseConnection,
        root: &agentic_runtime::entity::run::Model,
    ) -> Result<Option<Box<dyn AgentContext>>, String> {
        oxy_workspace_runtime::queued_analytics::requester::requester_platform(db, root, &self.host)
            .await
            .map(|context| context.map(Context::boxed))
            .map_err(|e| e.to_string())
    }

    fn preagg_context(
        &self,
        workspace_id: Uuid,
        cache: Option<RefreshKeys>,
        renewal_threshold_secs: Option<u64>,
        freshness: RollupFreshness,
    ) -> Option<PreaggContext> {
        oxy_workspace_runtime::preagg_context::preagg_context(
            workspace_id,
            cache,
            renewal_threshold_secs,
            freshness,
        )
    }

    async fn flight(
        &self,
        project_id: Uuid,
        ns: &'static str,
        scope: &str,
        sql: &str,
        refresh: bool,
    ) -> Flight {
        if refresh {
            return Flight::Run;
        }
        match oxy_workspace_runtime::result_cache::begin(project_id, ns, scope, sql).await {
            oxy_workspace_runtime::result_cache::Flight::Hit(body) => Flight::Hit(body),
            oxy_workspace_runtime::result_cache::Flight::Lead(guard) => {
                Flight::Lead(FlightGuard(Box::new(guard)))
            }
            oxy_workspace_runtime::result_cache::Flight::Run => Flight::Run,
        }
    }

    fn cache(&self, project_id: Uuid, ns: &'static str, scope: &str, sql: &str, body: Bytes) {
        oxy_workspace_runtime::result_cache::put(project_id, ns, scope, sql, body)
    }

    fn string_literal(&self, database_type: &DatabaseType) -> StringLiteral {
        oxy_workspace_runtime::string_literal::string_literal_of(database_type)
    }

    async fn request_lazy_compile(&self, db: &sea_orm::DatabaseConnection, project_id: Uuid) {
        self.host
            .compile()
            .request_lazy_compile(db, project_id)
            .await;
    }
}
