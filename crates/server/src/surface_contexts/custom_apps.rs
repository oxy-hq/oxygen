//! `oxy-api-custom-apps`' function seams over the workspace runtime (domain
//! S3-7, CA-c): [`DataPlaneQueryExecutor`], the production
//! `FunctionQueryExecutor` an Oxy Function's `ctx.query` / `ctx.warehouse` /
//! `ctx.semantic` run through, and [`OxyFunctionContext`], the production
//! `FunctionProjectContext`, a newtype over the request's `OxyProjectContext`.
//!
//! Both sat in `oxy-api-custom-apps` (`functions::{function_query,
//! function_context}`) until the custom-app surfaces left the workspace
//! runtime: they are the only part of the function runtime that names it, so
//! they come up to the composition root, as every surface's context adapter
//! does (`surface_contexts`). The runtime still depends on the
//! `oxy_surface_core::function_seam` traits only.
//!
//! The executor shares the read-only gate and the outer-LIMIT wrap with the
//! bundle's `POST /projects/{project_id}/query` (`oxy-api-custom-apps-agent`'s
//! `data_plane::query`) through `oxy_custom_apps::read_only_sql`, so the
//! safety rules cannot drift between the two call sites.
//!
//! **No log lines here, by design.** This module's path carries the
//! `custom_apps` marker, as its old one did, so Sentry drops whatever it would
//! write (`oxy_telemetry::sentry_filter`). It writes nothing;
//! `writes_no_log_lines` below keeps it that way.

use std::sync::Arc;

use agentic_connector::ConnectorError;
use agentic_connector::DatabaseConnector;
use agentic_connector::typed_rows::typed_stream_to_json_objects;
use agentic_core::airconductor::TaskScope;
use agentic_runtime::airway_request::StartAirwayRequest;
use agentic_runtime::drivers::{AirwayRuns, StartAirway};
use agentic_runtime::platform::PlatformContext;
use agentic_runtime::project_host::ProjectHost;
use oxy_custom_apps::read_only_sql::{is_read_only_sql, wrap_with_limit};
use oxy_shared::errors::OxyError;
use oxy_surface_core::function_seam::FunctionQueryExecutor;
use oxy_surface_core::function_seam::{
    AppFunctionTaskError, AppFunctionTaskQueued, AppFunctionTaskStart, DecisionDetailQuery,
    DecisionLatestRun, DecisionLiveTarget, DecisionRunError, DecisionRunStart, DecisionRuns,
    FunctionProjectContext,
};
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use sea_orm::DatabaseConnection;
use serde_json::Value as JsonValue;
use uuid::Uuid;

/// The request's project context, as an Oxy Function sees it, with the airway
/// driver port its Airway seed starts on.
pub struct OxyFunctionContext(pub Arc<OxyProjectContext>, pub Arc<dyn AirwayRuns>);

impl OxyFunctionContext {
    pub fn new(context: OxyProjectContext, airway: Arc<dyn AirwayRuns>) -> Self {
        Self(Arc::new(context), airway)
    }
}

#[async_trait::async_trait]
impl FunctionProjectContext for OxyFunctionContext {
    fn workspace(&self) -> &dyn oxy_config::workspace_source::WorkspaceSource {
        OxyProjectContext::workspace_manager(&self.0)
    }

    fn preagg_context(
        &self,
        cache: Option<
            Arc<std::sync::RwLock<oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache>>,
        >,
        renewal_threshold_secs: Option<u64>,
        freshness: oxy_airlayer_compat::query::rollup_freshness::RollupFreshness,
    ) -> Option<oxy_airlayer_compat::query::compile::PreaggContext> {
        // Keyed by the workspace the function reads (its source), as the host
        // keyed it before this moved here.
        oxy_workspace_runtime::preagg_context::preagg_context(
            OxyProjectContext::workspace_manager(&self.0).workspace_id(),
            cache,
            renewal_threshold_secs,
            freshness,
        )
    }

    async fn build_connector_for(
        &self,
        db_name: &str,
    ) -> Result<Arc<dyn DatabaseConnector>, OxyError> {
        OxyProjectContext::build_connector_for(&self.0, db_name).await
    }

    async fn build_app_airhouse_connector(
        &self,
        app_slug: &str,
        schema: &str,
    ) -> Result<Arc<dyn DatabaseConnector>, OxyError> {
        oxy_workspace_runtime::app_airhouse::connector(
            self.0.workspace_id(),
            app_slug,
            schema,
            oxy_surface_core::config::BootConfig::current()
                .airhouse_pool
                .ceiling(),
        )
        .await
    }

    async fn build_app_airhouse_reader(
        &self,
        app_slug: &str,
        schema: &str,
    ) -> Result<Arc<dyn DatabaseConnector>, OxyError> {
        oxy_workspace_runtime::app_airhouse::reader(
            self.0.workspace_id(),
            app_slug,
            schema,
            oxy_surface_core::config::BootConfig::current()
                .airhouse_pool
                .ceiling(),
        )
        .await
    }

    async fn start_airway_seed(
        &self,
        // The port's own database, the process's (`oxy-server` builds both
        // from one `AgenticState`), seeds the run.
        _db: &DatabaseConnection,
        request: StartAirwayRequest,
    ) -> Result<String, String> {
        // `TaskScope::Global` seeds the run on the global queue with NO
        // co-located coordinator — the worker fleet drives it to completion —
        // so this returns the run id immediately (an ELT run routinely
        // outlasts a function's timeout; see the caller in `host::airway_run`).
        let workspace_id = self.0.workspace_id();
        let platform: Arc<dyn PlatformContext> = self.0.clone();
        self.1
            .start(StartAirway {
                platform,
                request,
                scope: TaskScope::Global,
                workspace_id,
            })
            .await
            .map_err(|e| format!("failed to start airway run: {e}"))
    }

    /// `ctx.tasks.enqueue`: the task the host built, on this binary's task
    /// queue (`runtime_host::task_queue`), keyed and capped.
    async fn enqueue_app_function(
        &self,
        db: &DatabaseConnection,
        start: AppFunctionTaskStart,
    ) -> Result<AppFunctionTaskQueued, AppFunctionTaskError> {
        let queue = crate::runtime_host::task_queue();
        oxy_custom_apps_host::host::tasks_op::queue_task(db, queue.as_ref(), start).await
    }

    /// `ctx.math.simulate` / `optimize`: the public route's start, as the app, through the
    /// decision surface the composition root installed (`SurfaceSeams::decision_runs`).
    async fn start_decision_run(
        &self,
        db: &DatabaseConnection,
        start: DecisionRunStart,
    ) -> Result<Uuid, DecisionRunError> {
        decision_runs()?.start_for_app(db, start).await
    }

    /// `ctx.math.run`: the poll route's view of one of the app's own runs.
    async fn read_decision_run(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        app_slug: &str,
        run_id: Uuid,
    ) -> Result<Option<serde_json::Value>, DecisionRunError> {
        decision_runs()?
            .read_for_app(db, workspace_id, app_slug, run_id)
            .await
    }

    /// `ctx.math.latestRun`: the newest done run of a decision and mode the app may read.
    async fn latest_decision_run(
        &self,
        db: &DatabaseConnection,
        query: DecisionLatestRun,
    ) -> Result<Option<serde_json::Value>, DecisionRunError> {
        decision_runs()?.latest_for_app(db, query).await
    }

    /// `ctx.math.detail`: the per-entity detail of a run the app may read.
    async fn read_decision_detail(
        &self,
        db: &DatabaseConnection,
        query: DecisionDetailQuery,
    ) -> Result<Option<serde_json::Value>, DecisionRunError> {
        decision_runs()?.detail_for_app(db, query).await
    }

    /// `ctx.math.liveParameters`: the decision's stored live values and overrides.
    async fn read_decision_live(
        &self,
        db: &DatabaseConnection,
        target: DecisionLiveTarget,
    ) -> Result<serde_json::Value, DecisionRunError> {
        decision_runs()?.read_live_for_app(db, target).await
    }

    /// `ctx.math.setLiveParameters`: the app's write of its own levers' rows.
    async fn write_decision_live(
        &self,
        db: &DatabaseConnection,
        target: DecisionLiveTarget,
        body: serde_json::Value,
    ) -> Result<serde_json::Value, DecisionRunError> {
        decision_runs()?.write_live_for_app(db, target, body).await
    }
}

/// The installed decision surface, or the refusal a process without one gives.
fn decision_runs() -> Result<&'static Arc<dyn DecisionRuns>, DecisionRunError> {
    oxy_surface_core::seams::decision_runs().ok_or_else(|| {
        DecisionRunError::Internal("this process cannot start or read decision runs".into())
    })
}

/// Execute read-only SQL for an Oxy Function's `ctx.query`, returning the
/// rows as JSON objects capped at `max_rows`. Shares the read-only gate and
/// outer-LIMIT wrap with the custom-app `/query` endpoint so the safety
/// rules can't drift between the two call sites. Errors are returned as
/// human-readable strings (the function runtime surfaces them to the isolate
/// as a rejected promise).
pub async fn execute_function_query(
    connector: Arc<dyn DatabaseConnector>,
    sql: &str,
    max_rows: usize,
) -> Result<Vec<JsonValue>, String> {
    if !is_read_only_sql(sql) {
        return Err("only SELECT/WITH queries are allowed".to_string());
    }
    let limited_sql = wrap_with_limit(sql, max_rows);
    let stream = connector
        .execute_query_full(&limited_sql)
        .await
        .map_err(|e| match e {
            ConnectorError::QueryFailed(detail) => {
                format!("query failed: {}", detail.message)
            }
            ConnectorError::ConnectionError(msg) => format!("warehouse connection failed: {msg}"),
            ConnectorError::Other(msg) => format!("query execution failed: {msg}"),
        })?;
    // `typed_stream_to_json_objects` returns `(rows, connector_truncated)`; the
    // function runtime tracks truncation itself via a +1 overfetch
    // (`host::query_with_truncation`), so drop the flag here and return the rows.
    typed_stream_to_json_objects(stream)
        .await
        .map(|(objects, _truncated)| objects)
        .map_err(|e| format!("failed to convert query results: {e}"))
}

/// Production
/// [`FunctionQueryExecutor`]
/// — delegates to `execute_function_query` so the read-only gate and
/// outer-LIMIT wrap stay shared with the custom-app `/query` endpoint.
///
/// Stateless: constructed at the composition root (the serve router / the
/// scheduled-function worker) and handed to the function runtime as a trait
/// object, so the runtime never imports this module. See
/// `oxy_surface_core::function_seam::FunctionQueryExecutor`.
pub struct DataPlaneQueryExecutor {
    /// The host ports every project context it builds carries.
    host: oxy_workspace_runtime::runtime_host::RuntimeHost,
    /// The airway driver port a function's Airway seed starts on (depth
    /// agentic-4 B4b), carried by every function context it builds.
    airway: Arc<dyn agentic_runtime::drivers::AirwayRuns>,
}

impl DataPlaneQueryExecutor {
    /// An executor whose contexts carry `host` and `airway` (`oxy-server`
    /// passes its own, the airway port over its `AgenticState`).
    pub fn new(
        host: oxy_workspace_runtime::runtime_host::RuntimeHost,
        airway: Arc<dyn agentic_runtime::drivers::AirwayRuns>,
    ) -> Self {
        Self { host, airway }
    }
}

#[async_trait::async_trait]
impl FunctionQueryExecutor for DataPlaneQueryExecutor {
    async fn execute(
        &self,
        connector: Arc<dyn DatabaseConnector>,
        sql: &str,
        max_rows: usize,
    ) -> Result<Vec<JsonValue>, String> {
        execute_function_query(connector, sql, max_rows).await
    }

    async fn build_project_context(
        &self,
        workspace: &entity::workspaces::Model,
        user_id: Uuid,
        project_id: Uuid,
        role: Option<oxy_authz::WorkspaceRole>,
    ) -> Result<Arc<dyn FunctionProjectContext>, ()> {
        // The row the caller already read stands in for the revision lookup.
        oxy_workspace_runtime::custom_apps_gates::build_project_context_with_fresh_workspace(
            workspace, user_id, project_id, role, &self.host,
        )
        .await
        .map(|ctx| {
            Arc::new(OxyFunctionContext::new(ctx, self.airway.clone()))
                as Arc<dyn FunctionProjectContext>
        })
        .map_err(|_| ())
    }

    async fn resolve_caller_role(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        org_id: Uuid,
        caller: &oxy_authz::Caller,
    ) -> Option<(oxy_authz::WorkspaceRole, bool)> {
        oxy_workspace_runtime::request::workspace_context::resolve_effective_role(
            db,
            workspace_id,
            org_id,
            caller,
        )
        .await
        .ok()
        .map(|(_, role, is_global_override)| (role, is_global_override))
    }

    /// The read plane's one invalidator (`custom_apps_read_plane`), over the
    /// platform database, which every function run's writes announce through.
    fn relation_invalidator(&self) -> Arc<dyn oxy_shared::read_plane::RelationInvalidator> {
        crate::custom_apps_read_plane::function_host_invalidator()
    }
}

#[cfg(test)]
mod tests {
    /// The `custom_apps` marker drops every line this module writes from
    /// Sentry (see the module doc). Nothing is lost while it writes none.
    #[test]
    fn writes_no_log_lines() {
        let source = include_str!("custom_apps.rs");
        let production = source
            .split("#[cfg(test)]")
            .next()
            .expect("the production half");
        for needle in [
            "tracing::",
            "error!(",
            "warn!(",
            "info!(",
            "debug!(",
            "trace!(",
            "event!(",
        ] {
            assert!(
                !production.contains(needle),
                "{needle} in surface_contexts/custom_apps.rs: its lines would be dropped from \
                 Sentry by the `custom_apps` marker; log from a kept module instead, or add \
                 the path to `CUSTOM_APPS_MARKER_EXEMPT`"
            );
        }
    }
}
