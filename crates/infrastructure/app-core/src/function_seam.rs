//! Dependency-inversion seam for custom-app functions — always compiled.
//!
//! These two traits are the ABSTRACT contract between the function runtime and
//! the rest of the app. They live here so the call sites (the serve-router wiring, the
//! `OxyProjectContext` adapter, the data-plane executor) can name them without
//! depending on the V8 runtime (`runtime.rs`), which holds the concrete
//! implementation.
//!
//! Lives in `oxy-surface-core` because both sides of it are outside the custom-apps
//! crate: the data plane and `agentic_wiring` implement it, the function runtime
//! and the composition roots name it, from here: nothing re-exports it.
//!
//! This is the ONE canonical path: gated and non-gated code alike import these
//! two traits from `function_seam::` — `runtime` (the V8 impl) does not re-export them, so
//! a new call site can't accidentally reach for a gated path and break the
//! feature-off build again.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::http::{HeaderMap, Method, Uri};
use axum::response::Response;

/// One `<method> /customer-apps/<org>/<app>/fn/<name>` request, as the serve
/// route hands it to the function runtime once it has split the path.
pub struct FunctionRequest<'a> {
    pub org_slug: &'a str,
    pub app_slug: &'a str,
    pub function_name: &'a str,
    pub method: Method,
    /// The URI the outer stack routed on, kept whole: `?refresh` is read from
    /// it, and a replica replays it to the Factory.
    pub uri: Uri,
    pub headers: HeaderMap,
    pub body: axum::body::Bytes,
}

/// The function runtime's answer to a [`FunctionRequest`].
pub type FunctionResponse<'a> = Pin<Box<dyn Future<Output = Response> + Send + 'a>>;

/// Runs a function's read-only SQL against a warehouse `connector`, capped at
/// `max_rows` rows, returning the rows as JSON objects.
///
/// This seam owns the contract (the runtime consumes it); the production
/// implementation (`oxy_server::surface_contexts::custom_apps::DataPlaneQueryExecutor`) lives in the shared
/// data plane so the read-only gate and outer-LIMIT wrap stay shared with the
/// `/query` endpoint, and is injected at the composition root (the serve router
/// and the scheduled-function worker). Depending on this trait rather than
/// importing `data_plane::query` is what lets the custom-apps boundary test
/// (`tests/custom_apps/custom_apps_boundary.rs`) drop that seam — and lets a test drive the
/// runtime with a fake executor.
#[async_trait::async_trait]
pub trait FunctionQueryExecutor: Send + Sync {
    async fn execute(
        &self,
        connector: Arc<dyn agentic_core::connector::DatabaseConnector>,
        sql: &str,
        max_rows: usize,
    ) -> Result<Vec<serde_json::Value>, String>;

    /// The project context a function invocation runs against, built from its
    /// workspace row: warehouse connectors, workspace config and the Airway
    /// seed ([`FunctionProjectContext`]). The production executor
    /// (`oxy_server::surface_contexts::custom_apps::DataPlaneQueryExecutor`) builds it from the data
    /// plane's own composition root (`custom_apps_gates`), so the runtime
    /// depends on this trait and not on `agentic_wiring`. The default refuses:
    /// an executor with no data plane behind it (a test fake) cannot build one.
    async fn build_project_context(
        &self,
        _workspace: &entity::workspaces::Model,
        _user_id: uuid::Uuid,
        _project_id: uuid::Uuid,
        _role: Option<oxy_authz::WorkspaceRole>,
    ) -> Result<Arc<dyn FunctionProjectContext>, ()> {
        tracing::error!(
            "custom-app function invoked through a FunctionQueryExecutor that cannot build a project context"
        );
        Err(())
    }

    /// The caller's effective role in `workspace_id` (of org `org_id`), as the
    /// workspace middleware resolves it, and whether that role was
    /// synthesized (an operator's override rather than real membership).
    /// `None` when there is none or it cannot be read. What a function's
    /// warehouse credential is minted for on the user path. Required (domain
    /// S3-7): the production executor asks the workspace runtime
    /// (`request::workspace_context::resolve_effective_role`).
    async fn resolve_caller_role(
        &self,
        db: &sea_orm::DatabaseConnection,
        workspace_id: uuid::Uuid,
        org_id: uuid::Uuid,
        caller: &oxy_authz::Caller,
    ) -> Option<(oxy_authz::WorkspaceRole, bool)>;

    /// Where the writes a function run committed are announced (hook H5 of
    /// the function read plane), so a cached result that read them is
    /// dropped. Every run of every function announces through it. Required:
    /// a default would drop every invalidation unseen once a result cache is
    /// wired. An executor with no cache behind it returns [`NoInvalidation`].
    fn relation_invalidator(&self) -> Arc<dyn oxy_shared::read_plane::RelationInvalidator>;
}

/// The relation invalidator of an executor with no result cache behind it:
/// it drops every invalidation.
pub struct NoInvalidation;

#[async_trait::async_trait]
impl oxy_shared::read_plane::RelationInvalidator for NoInvalidation {
    async fn invalidate(&self, _invalidation: oxy_shared::read_plane::Invalidation) {}
}

/// Runs a `/fn/<name>` request through the function runtime.
///
/// The runtime lives in `oxy-api-custom-apps`, above `oxy-app`; the one
/// `oxy-app` handler that runs a function on a person's behalf (a
/// notification's function action) reaches it through this object, which the
/// composition root builds over its driver ports (`oxy-server`'s
/// `custom_apps_seams::function_runtime`; a `SurfaceSeams` field before depth
/// agentic-4 B4b) and the router layers onto the API tree as an `Extension`.
pub trait FunctionRuntime: Send + Sync {
    /// Run one request exactly as `POST /customer-apps/<org>/<app>/fn/<name>`
    /// would: authentication, app access, the environment gate, the
    /// function's capability gates, its rate limit, the invocation row.
    fn handle<'a>(&'a self, request: FunctionRequest<'a>) -> FunctionResponse<'a>;
}

/// The per-invocation project context a function runs against — warehouse
/// connectors, workspace config, and the Airway seed. This seam owns the
/// contract (the runtime consumes it); the production impl is
/// `oxy_server::surface_contexts::custom_apps::OxyFunctionContext`, a
/// newtype over `OxyProjectContext` (depth E6), so the runtime depends on the
/// trait rather than on the workspace runtime. Injected at `ProjectFunctionHost`
/// construction, exactly like [`FunctionQueryExecutor`].
///
/// `start_airway_seed` wraps `start_airway_run` so the pipeline's
/// `WorkspaceContext` requirement stays behind the impl, off the boundary.
#[async_trait::async_trait]
pub trait FunctionProjectContext: Send + Sync {
    /// The workspace, through its read ports (depth G4c): the configured
    /// databases and the default one, the revision, the semantic scan, the
    /// disk probes and the secrets. `WorkspaceSource` rather than the
    /// working-copy extension, because no function reads a working-copy-only
    /// path.
    fn workspace(&self) -> &dyn oxy_config::workspace_source::WorkspaceSource;

    /// The rollup short-circuit for this workspace's semantic compile, from
    /// the composition's Layer-1 `cache` and `renewal_threshold_secs`: `None`
    /// with no cache, and under a staging pin. Required (domain S3-7): the
    /// production context asks the workspace runtime
    /// (`preagg_context::preagg_context`), which knows where rollups live.
    fn preagg_context(
        &self,
        cache: Option<
            Arc<std::sync::RwLock<oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache>>,
        >,
        renewal_threshold_secs: Option<u64>,
        freshness: oxy_airlayer_compat::query::rollup_freshness::RollupFreshness,
    ) -> Option<oxy_airlayer_compat::query::compile::PreaggContext>;

    /// Build a warehouse connector for `db_name`.
    async fn build_connector_for(
        &self,
        db_name: &str,
    ) -> Result<Arc<dyn agentic_core::connector::DatabaseConnector>, oxy_shared::errors::OxyError>;

    /// The Airhouse connection `ctx.airhouse` writes an app's own facts through:
    /// minted for the app whoever invoked it, and asked to be confined to
    /// `schema`. Every statement is still checked host-side first.
    async fn build_app_airhouse_connector(
        &self,
        app_slug: &str,
        schema: &str,
    ) -> Result<Arc<dyn agentic_core::connector::DatabaseConnector>, oxy_shared::errors::OxyError>;

    /// An unscoped Reader for the app, which `ctx.airhouse.query` reads on
    /// under the `snapshot` mode: Airhouse refuses time travel on a
    /// schema-scoped Writer. It can write nothing. `schema` is the app's own,
    /// named for the audit subject. A context that cannot mint one refuses.
    async fn build_app_airhouse_reader(
        &self,
        app_slug: &str,
        schema: &str,
    ) -> Result<Arc<dyn agentic_core::connector::DatabaseConnector>, oxy_shared::errors::OxyError>
    {
        let _ = (app_slug, schema);
        Err(oxy_shared::errors::OxyError::ConfigurationError(
            "ctx.airhouse: this context cannot mint an app Reader".into(),
        ))
    }

    /// Seed an Airway run (`ctx.airway.run`) against `db`, returning the run id.
    async fn start_airway_seed(
        &self,
        db: &sea_orm::DatabaseConnection,
        request: agentic_core::airway_request::StartAirwayRequest,
    ) -> Result<String, String>;

    /// Queue a decision run as the app `start` names (`ctx.math.simulate` /
    /// `optimize`), returning its id. The production impl is the public
    /// route's own start (`oxy_api_decision`'s `start_run`, through [`DecisionRuns`]), so a
    /// decision of another app is not found. A context that cannot start one
    /// refuses.
    async fn start_decision_run(
        &self,
        db: &sea_orm::DatabaseConnection,
        start: DecisionRunStart,
    ) -> Result<uuid::Uuid, DecisionRunError> {
        let _ = (db, start);
        Err(DecisionRunError::Internal(
            "this context cannot start a decision run".into(),
        ))
    }

    /// Queue a task for one of the app's own functions (`ctx.tasks.enqueue`),
    /// keyed so a live task holding `start.key` absorbs it, and refused when
    /// the app's environment already holds `start.live_cap` live tasks. The
    /// host has checked the target and built the task; the production impl
    /// puts it on the task queue (`agentic_runtime::app_function_queue::
    /// enqueue_app_function_task_capped`). A context that cannot queue one
    /// refuses.
    async fn enqueue_app_function(
        &self,
        db: &sea_orm::DatabaseConnection,
        start: AppFunctionTaskStart,
    ) -> Result<AppFunctionTaskQueued, AppFunctionTaskError> {
        let _ = (db, start);
        Err(AppFunctionTaskError::Internal(
            "this context cannot queue a task".into(),
        ))
    }

    /// A decision run of `workspace_id` that belongs to the app `app_slug`, as
    /// the poll route renders it (`ctx.math.run`); `None` for a run that is not
    /// there or is another app's. A context that cannot read one refuses.
    async fn read_decision_run(
        &self,
        db: &sea_orm::DatabaseConnection,
        workspace_id: uuid::Uuid,
        app_slug: &str,
        run_id: uuid::Uuid,
    ) -> Result<Option<serde_json::Value>, DecisionRunError> {
        let _ = (db, workspace_id, app_slug, run_id);
        Err(DecisionRunError::Internal(
            "this context cannot read a decision run".into(),
        ))
    }

    /// The newest `done` run of `query`'s decision and mode in its environment that its
    /// app may read, as the poll route renders it (`ctx.math.latestRun`); `None` when
    /// there is none. A context that cannot read one refuses.
    async fn latest_decision_run(
        &self,
        db: &sea_orm::DatabaseConnection,
        query: DecisionLatestRun,
    ) -> Result<Option<serde_json::Value>, DecisionRunError> {
        let _ = (db, query);
        Err(DecisionRunError::Internal(
            "this context cannot read a decision run".into(),
        ))
    }

    /// The per-entity per-step detail of a run the app may read (`ctx.math.detail`), as
    /// the detail route renders it, unscoped as `ctx.math.run` is; `None` when there is
    /// no such run or it is another app's. A context that cannot read one refuses.
    async fn read_decision_detail(
        &self,
        db: &sea_orm::DatabaseConnection,
        query: DecisionDetailQuery,
    ) -> Result<Option<serde_json::Value>, DecisionRunError> {
        let _ = (db, query);
        Err(DecisionRunError::Internal(
            "this context cannot read a decision run's detail".into(),
        ))
    }

    /// The decision's stored live values and hand overrides
    /// (`ctx.math.liveParameters`), for an app that lists it. A context that cannot
    /// read them refuses.
    async fn read_decision_live(
        &self,
        db: &sea_orm::DatabaseConnection,
        target: DecisionLiveTarget,
    ) -> Result<serde_json::Value, DecisionRunError> {
        let _ = (db, target);
        Err(DecisionRunError::Internal(
            "this context cannot read live decision parameters".into(),
        ))
    }

    /// Store and remove the app's live values and hand overrides
    /// (`ctx.math.setLiveParameters`, `body` without the name). A context that cannot
    /// write them refuses.
    async fn write_decision_live(
        &self,
        db: &sea_orm::DatabaseConnection,
        target: DecisionLiveTarget,
        body: serde_json::Value,
    ) -> Result<serde_json::Value, DecisionRunError> {
        let _ = (db, target, body);
        Err(DecisionRunError::Internal(
            "this context cannot write live decision parameters".into(),
        ))
    }
}

/// Starts and reads decision runs for `ctx.math`: the decision surface
/// (`oxy-api-decision`) implements it, and the composition root hands it to
/// `oxy-app` (`SurfaceSeams::decision_runs`), whose project context answers
/// [`FunctionProjectContext::start_decision_run`] / `read_decision_run` with it.
#[async_trait::async_trait]
pub trait DecisionRuns: Send + Sync {
    /// The public route's start, as the app `start` names.
    async fn start_for_app(
        &self,
        db: &sea_orm::DatabaseConnection,
        start: DecisionRunStart,
    ) -> Result<uuid::Uuid, DecisionRunError>;

    /// The poll route's view of one of the app's own runs; `None` for a run that
    /// is not there or is another app's.
    async fn read_for_app(
        &self,
        db: &sea_orm::DatabaseConnection,
        workspace_id: uuid::Uuid,
        app_slug: &str,
        run_id: uuid::Uuid,
    ) -> Result<Option<serde_json::Value>, DecisionRunError>;

    /// The newest `done` run of a decision and mode the app may read.
    async fn latest_for_app(
        &self,
        db: &sea_orm::DatabaseConnection,
        query: DecisionLatestRun,
    ) -> Result<Option<serde_json::Value>, DecisionRunError>;

    /// The detail of a run the app may read; `None` when there is none or it is another app's.
    async fn detail_for_app(
        &self,
        db: &sea_orm::DatabaseConnection,
        query: DecisionDetailQuery,
    ) -> Result<Option<serde_json::Value>, DecisionRunError>;

    /// The decision's stored live values and overrides, for an app that lists it.
    async fn read_live_for_app(
        &self,
        db: &sea_orm::DatabaseConnection,
        target: DecisionLiveTarget,
    ) -> Result<serde_json::Value, DecisionRunError>;

    /// Check and apply an app's write of its own levers' live values and overrides.
    async fn write_live_for_app(
        &self,
        db: &sea_orm::DatabaseConnection,
        target: DecisionLiveTarget,
        body: serde_json::Value,
    ) -> Result<serde_json::Value, DecisionRunError>;
}

/// What `ctx.tasks.enqueue` asks the queue for, built by the host: the task
/// (its app, function, environment, trigger `task` and wake), the workspace
/// its run belongs to, the target's retry policy and concurrency group, the
/// key, when it may start and the cap on the environment's live tasks.
#[derive(Debug, Clone)]
pub struct AppFunctionTaskStart {
    pub workspace_id: uuid::Uuid,
    pub policy: Option<agentic_core::delegation::TaskPolicy>,
    /// The target's manifest `concurrency` block, when it is in a group.
    pub concurrency: Option<agentic_core::concurrency_group::GroupSpec>,
    pub task: agentic_core::app_function_task::AppFunctionTask,
    pub key: String,
    /// `None`: claimable now.
    pub available_at: Option<chrono::DateTime<chrono::FixedOffset>>,
    pub live_cap: u64,
}

/// What an enqueue did: queued a task, or joined the live one holding its key.
/// Each names the task's run (its task id too).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppFunctionTaskQueued {
    Queued(String),
    Joined(String),
}

/// Why a task was not queued.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AppFunctionTaskError {
    /// The app's environment holds this many live tasks, at or past the cap.
    #[error("{live} live tasks")]
    Full { live: u64 },
    /// The platform failed. The text is for the logs, not the app.
    #[error("{0}")]
    Internal(String),
}

/// `ctx.math.latestRun(name, { mode })`: the app and workspace are the host's, the
/// environment the function's own (a staging function reads staging's runs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionLatestRun {
    pub workspace_id: uuid::Uuid,
    pub app_slug: String,
    pub decision_name: String,
    pub mode: DecisionRunMode,
    pub environment: DecisionRunEnvironment,
}

/// `ctx.math.detail(runId, { candidate?, entity?, field?, limit? })`: the app and workspace
/// are the host's; the filters are the detail route's (`limit` clamped to 1..=10 000).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionDetailQuery {
    pub workspace_id: uuid::Uuid,
    pub app_slug: String,
    pub run_id: uuid::Uuid,
    pub candidate: Option<u32>,
    pub entity: Option<String>,
    pub field: Option<String>,
    pub limit: Option<u32>,
}

/// Whose live parameters `ctx.math.liveParameters` / `setLiveParameters` reads or writes:
/// the calling function's app, workspace and org (the host's, never the payload's) and the
/// decision it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionLiveTarget {
    pub workspace_id: uuid::Uuid,
    pub org_id: uuid::Uuid,
    pub app_slug: String,
    pub decision_name: String,
}

/// What `ctx.math.simulate` / `optimize` asks to start. The app is the host's
/// (the function's own), never the function's to name.
#[derive(Debug, Clone, PartialEq)]
pub struct DecisionRunStart {
    pub workspace_id: uuid::Uuid,
    pub org_id: uuid::Uuid,
    /// The calling function's app: the run is started as it.
    pub app_slug: String,
    pub decision_name: String,
    pub mode: DecisionRunMode,
    /// `evaluate`'s candidates, each `{ <param>: value }`; empty for `optimize`.
    pub candidates: Vec<serde_json::Map<String, serde_json::Value>>,
    pub budgets: DecisionRunBudgets,
    pub environment: DecisionRunEnvironment,
    pub keep_detail: bool,
    /// `backtest`'s past window.
    pub window: Option<oxy_decision_wire::window::DecisionWindow>,
    /// `backtest`'s then-live parameters; `None` reads `currentParameters` as of the
    /// window's start.
    pub parameters: Option<serde_json::Map<String, serde_json::Value>>,
    /// `optimize`'s parameters held at their live values: the search never moves them.
    pub hold: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionRunMode {
    Evaluate,
    Optimize,
    /// Replay a past window on actual inputs; with candidates, a counterfactual replay.
    Backtest,
}

/// Whose build the run's module comes from (ruling R-a1): production's, or
/// staging's for a run a non-production function started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionRunEnvironment {
    Production,
    Staging,
}

/// The budgets a function asks for, as `ctx.math` takes them. Each only lowers
/// the server's and the spec's caps. A key off this list is refused rather
/// than ignored, so a misspelt budget never silently runs uncapped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionRunBudgets {
    #[serde(default)]
    pub max_cells: Option<u64>,
    #[serde(default)]
    pub wall_seconds: Option<u64>,
}

/// Why a decision run was not started or read: the start route's classes.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DecisionRunError {
    /// An option, a candidate or the decision itself is not one that runs.
    #[error("{0}")]
    BadRequest(String),
    /// No such decision, or one of another app: the same answer.
    #[error("{0}")]
    NotFound(String),
    /// The workspace is at its in-flight cap.
    #[error("{0}")]
    TooMany(String),
    /// The workspace has nothing compiled yet; a retry may succeed.
    #[error("{0}")]
    Retryable(String),
    /// The platform failed. The text is for the logs, not the app.
    #[error("{0}")]
    Internal(String),
}
