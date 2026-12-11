//! What this surface's data plane reads the workspace runtime through (domain
//! S3-7, CA-d), so it never names `oxy-workspace-runtime`:
//!
//! - the metric tree's runner and executors, through the shared metric-executor
//!   port ([`oxy_workspace_request::WorkspaceMetricExecutors`]);
//! - everything else, through [`AgentWorkspaces`]: the semantic boundary the
//!   metric-tree twins enter by (the shape of `oxy-api-world-model`'s
//!   `CustomAppBoundaries`), the gated caller's project context `/query` and
//!   `/semantic-query` run on, the rollup short-circuit, the project-scoped
//!   result cache and the SQL string literal of a database type; and, for the
//!   ask and the automation run, the context they are driven on as their
//!   caller (the handler's, the driver's rebuild of it, and a workspace
//!   request's recorded requester for recovery).
//!
//! And what a preview-mode automation run is queued and started through, so
//! it never names `oxy-previews`: [`EnvironmentPreviewRuns`].
//!
//! One production implementation each, in `oxy-server`
//! (`crates/server/src/workspace_metric_executors.rs`,
//! `crates/server/src/surface_contexts/custom_apps_agent.rs` and
//! `crates/server/src/surface_contexts/custom_apps_agent_preview_runs.rs`).

use std::sync::Arc;

use agentic_connector::{DatabaseConnector, StringLiteral};
use agentic_runtime::platform::PlatformContext;
use async_trait::async_trait;
use axum::response::Response;
pub use bytes::Bytes;
use oxy_airlayer_compat::query::compile::PreaggContext;
use oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache;
use oxy_airlayer_compat::query::rollup_freshness::RollupFreshness;
use oxy_airlayer_compat::{DatabaseConfig, SemanticLayer};
use oxy_authz::WorkspaceRole;
use oxy_config::model::DatabaseType;
use oxy_config::scan_dir::ScanDir;
use oxy_config::workspace_source::WorkspaceSource;
use oxy_shared::errors::OxyError;
use sea_orm::DatabaseConnection;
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

/// A caller's project context: the workspace it reads and its warehouse
/// connectors (`/query`, `/semantic-query`), and the platform an ask or an
/// automation run is driven on as that caller.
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
    /// The context as the agentic platform a run is driven on.
    fn platform(&self) -> Arc<dyn PlatformContext>;
    /// The identity the context acts as.
    fn subject(&self) -> Option<Uuid>;
    /// The workspace role it reads at; `None` for a caller's context, which
    /// carries no role.
    fn role(&self) -> Option<WorkspaceRole>;
}

/// What [`AgentWorkspaces::flight`] decided.
pub enum Flight {
    /// A fresh cached body: serve it.
    Hit(Bytes),
    /// This request computes the key; hold the guard until the body is cached.
    Lead(FlightGuard),
    /// Run the query without leading (refresh, or a leader that stored nothing).
    Run,
}

/// Opaque lead token: dropping it ends the flight and wakes the followers.
pub struct FlightGuard(#[allow(dead_code)] pub Box<dyn std::any::Any + Send + Sync>);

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

    /// The context a driver rebuilds for a recorded caller: `user_id` as
    /// subject, no role, at `staging_pin`, over `workspace` (re-read by the
    /// driver, so it names the promoted revision *now*); the refusal is the
    /// response the handler would have answered with.
    async fn caller_context(
        &self,
        workspace: &entity::workspaces::Model,
        user_id: Uuid,
        staging_pin: Option<Uuid>,
    ) -> Result<Box<dyn AgentContext>, Response>;

    /// The context a run a workspace request started is recovered on: its
    /// recorded requester, at the role the request resolved. `Ok(None)` when
    /// the run records none.
    async fn requester_context(
        &self,
        db: &DatabaseConnection,
        root: &agentic_runtime::entity::run::Model,
    ) -> Result<Option<Box<dyn AgentContext>>, String>;

    /// The rollup short-circuit for `workspace_id`: `None` with no `cache`,
    /// and under a staging pin.
    fn preagg_context(
        &self,
        workspace_id: Uuid,
        cache: Option<RefreshKeys>,
        renewal_threshold_secs: Option<u64>,
        freshness: RollupFreshness,
    ) -> Option<PreaggContext>;

    /// The project-scoped result cache's read plus single-flight for
    /// `(project_id, ns, scope, sql)`. `refresh` skips both the read and the
    /// wait (the request always runs). Call it after the auth gates and keep a
    /// returned [`Flight::Lead`] alive until after [`Self::cache`].
    async fn flight(
        &self,
        project_id: Uuid,
        ns: &'static str,
        scope: &str,
        sql: &str,
        refresh: bool,
    ) -> Flight;

    /// Store `body` under `(project_id, ns, scope, sql)`.
    fn cache(&self, project_id: Uuid, ns: &'static str, scope: &str, sql: &str, body: Bytes);

    /// How a database of `database_type` quotes a SQL string literal.
    fn string_literal(&self, database_type: &DatabaseType) -> StringLiteral;

    /// Queue a deduped lazy compile of `project_id` (the stateless-fleet
    /// refusal's retry signal).
    async fn request_lazy_compile(&self, db: &sea_orm::DatabaseConnection, project_id: Uuid);
}

/// A custom-app environment's preview automation run, as the request
/// registers it ([`EnvironmentPreviewRuns::register`]).
pub struct EnvironmentRun<'a> {
    pub run_id: Uuid,
    pub workspace_id: Uuid,
    /// `app-env/<app_id>/<environment>`.
    pub branch: &'a str,
    /// The revision the run reads.
    pub revision_id: Uuid,
    /// The automation's file path in `revision_id`.
    pub automation_path: &'a str,
    /// The run's variables and the app environment that asked.
    pub options: serde_json::Value,
    pub requested_by: Uuid,
}

/// The workspace preview queue, as a `workspace-actions: preview` automation
/// run uses it: whether the deployment runs previews at all, registering a run
/// beside its poll row, starting the next queued run, reading a run's branch
/// for a cancel, and ending the queued runs of closed poll rows. The queue is
/// the previews domain's; `oxy-server` implements this over it.
#[async_trait]
pub trait EnvironmentPreviewRuns: Send + Sync {
    /// Whether preview runs are on for this deployment (`OXY_PREVIEW_RUNS`).
    fn enabled(&self) -> bool;

    /// Queue `run` in `txn`, the caller's transaction, so it is written with
    /// the poll row or not at all.
    async fn register(
        &self,
        txn: &sea_orm::DatabaseTransaction,
        run: EnvironmentRun<'_>,
    ) -> Result<(), sea_orm::DbErr>;

    /// Start `workspace_id`'s oldest queued run if none is running there.
    async fn advance(
        &self,
        db: &sea_orm::DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<(), sea_orm::DbErr>;

    /// The branch of the preview automation run `run_id`: `None` when there
    /// is no such run, or it is not an automation (`procedure`) run.
    async fn procedure_run_branch(
        &self,
        db: &sea_orm::DatabaseConnection,
        run_id: Uuid,
    ) -> Result<Option<String>, sea_orm::DbErr>;

    /// End the queued preview run of every poll row closed `failed` or
    /// `cancelled` (`only`: just that run's).
    async fn end_queued_of_closed_polls(
        &self,
        db: &sea_orm::DatabaseConnection,
        only: Option<Uuid>,
    ) -> Result<(), sea_orm::DbErr>;
}
