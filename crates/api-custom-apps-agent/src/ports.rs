//! What this surface's data plane reads the workspace runtime through (domain
//! S3-7, CA-d), so it never names `oxy-workspace-runtime`:
//!
//! - the metric tree's runner and executors, through the shared metric-executor
//!   port ([`oxy_workspace_request::WorkspaceMetricExecutors`]);
//! - everything else, through [`AgentWorkspaces`]: the semantic boundary the
//!   metric-tree twins enter by (the shape of `oxy-api-world-model`'s
//!   `CustomAppBoundaries`), the gated caller's project context `/query` and
//!   `/semantic-query` run on, the rollup short-circuit, the project-scoped
//!   result cache and the SQL string literal of a database type.
//!
//! One production implementation each, in `oxy-server`
//! (`crates/server/src/workspace_metric_executors.rs` and
//! `crates/server/src/surface_contexts/custom_apps_agent.rs`).

use std::sync::Arc;

use agentic_connector::{DatabaseConnector, StringLiteral};
use async_trait::async_trait;
use axum::response::Response;
use oxy_airlayer_compat::query::compile::PreaggContext;
use oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache;
use oxy_airlayer_compat::query::rollup_freshness::RollupFreshness;
use oxy_airlayer_compat::{DatabaseConfig, SemanticLayer};
use oxy_config::model::DatabaseType;
use oxy_config::scan_dir::ScanDir;
use oxy_config::workspace_source::WorkspaceSource;
use oxy_shared::errors::OxyError;
use uuid::Uuid;

/// The gate's admitted caller, at the workspace row (`app.gated()`).
pub type GatedCaller<'a> = oxy_shared::gated_caller::GatedCaller<'a, entity::workspaces::Model>;

/// The refresh-key cache a rollup short-circuit reads.
pub type RefreshKeys = Arc<std::sync::RwLock<RefreshKeyCache>>;

/// One custom-app request's semantic boundary: the caller the gate admitted,
/// the workspace their context reads, and the scan it resolved. Holds the
/// scan's tempdir, so keep it alive for the whole run.
pub trait AgentBoundary: Send + Sync {
    /// The workspace the context reads, read-only: the metric tree needs its
    /// config and secrets, never the disk.
    fn source(&self) -> Arc<dyn WorkspaceSource>;
    /// The scan the boundary resolved.
    fn scan(&self) -> ScanDir;
    /// The caller the boundary was opened for.
    fn user_id(&self) -> Uuid;
    /// The project (workspace) it reads.
    fn project_id(&self) -> Uuid;
    /// The workspace's configured databases, as airlayer configs (empty on a
    /// replica that holds no working copy).
    fn databases(&self) -> Vec<DatabaseConfig>;
    /// The cached JSON answer for `(ns, key)` in this request's partition,
    /// unless `refresh`.
    fn cache_lookup(&self, ns: &'static str, key: &str, refresh: bool) -> Option<Response>;
    /// Store `body` (serialized JSON) under `(ns, key)` in this request's
    /// partition, and answer with it.
    fn cache_store(&self, ns: &'static str, key: &str, body: Vec<u8>) -> Response;
}

/// The gated caller's project context, as `/query` and `/semantic-query` use
/// it: the workspace it reads and its warehouse connectors.
#[async_trait]
pub trait AgentContext: Send + Sync {
    /// The workspace the context reads, read-only.
    fn source(&self) -> Arc<dyn WorkspaceSource>;
    /// The working copy's semantic scan path, for the replica that holds one:
    /// `/semantic-query`'s fallback when nothing is compiled (a diskless
    /// replica answers 503 before it gets here).
    fn working_copy_scan(&self) -> ScanDir;
    /// A warehouse connector for `database`, under the caller's role (and
    /// the request's write hold).
    async fn connector(&self, database: &str) -> Result<Arc<dyn DatabaseConnector>, OxyError>;
}

/// Opens the workspace a custom-app request the gate admitted reads.
#[async_trait]
pub trait AgentWorkspaces: Send + Sync {
    /// The semantic boundary for `caller`: its project context and scan,
    /// compile boundary first; on a stateless replica with nothing compiled,
    /// the `503 + X-Oxy-Needs-Recompile` response.
    async fn open_boundary(
        &self,
        caller: GatedCaller<'_>,
    ) -> Result<Box<dyn AgentBoundary>, Response>;

    /// Parse the semantic model from `scan` on the blocking pool; the
    /// refusal is the response.
    async fn load_layer(&self, scan: ScanDir) -> Result<SemanticLayer, Response>;

    /// The project context for `caller`; the refusal is the response.
    async fn context(&self, caller: GatedCaller<'_>) -> Result<Box<dyn AgentContext>, Response>;

    /// The rollup short-circuit for `workspace_id`: `None` with no `cache`,
    /// and under a staging pin.
    fn preagg_context(
        &self,
        workspace_id: Uuid,
        cache: Option<RefreshKeys>,
        renewal_threshold_secs: Option<u64>,
        freshness: RollupFreshness,
    ) -> Option<PreaggContext>;

    /// The project-scoped result cache's answer for `(project_id, ns, scope,
    /// sql)`, if any.
    fn cached(
        &self,
        project_id: Uuid,
        ns: &'static str,
        scope: &str,
        sql: &str,
    ) -> Option<Arc<Vec<u8>>>;

    /// Store `body` under `(project_id, ns, scope, sql)`.
    fn cache(&self, project_id: Uuid, ns: &'static str, scope: &str, sql: &str, body: Arc<Vec<u8>>);

    /// How a database of `database_type` quotes a SQL string literal.
    fn string_literal(&self, database_type: &DatabaseType) -> StringLiteral;

    /// Queue a deduped lazy compile of `project_id` (the stateless-fleet
    /// refusal's retry signal).
    async fn request_lazy_compile(&self, db: &sea_orm::DatabaseConnection, project_id: Uuid);
}
