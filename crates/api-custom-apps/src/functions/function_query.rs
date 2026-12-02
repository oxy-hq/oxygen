//! The function seam's production query executor: [`DataPlaneQueryExecutor`],
//! what an Oxy Function's `ctx.query` / `ctx.warehouse` / `ctx.semantic` run
//! through (`oxy_app_core::function_seam::FunctionQueryExecutor`), and the
//! project context it builds for an invocation
//! ([`super::function_context::OxyFunctionContext`]).
//!
//! It shares the read-only gate and the outer-LIMIT wrap with the bundle's
//! `POST /projects/{project_id}/query` (`oxy-api-custom-apps-agent`'s
//! `data_plane::query`) through `oxy_custom_apps::read_only_sql`, so the
//! safety rules cannot drift between the two call sites. It sat beside that
//! route in `data_plane::query` until domain CA3 (2026-12-02) cut the route
//! out into the agent piece; the executor stayed with the functions that run
//! on it, and `oxy-server` installs it on the function runtime as before.

use std::sync::Arc;

use agentic_connector::{ConnectorError, DatabaseConnector};
use oxy_app_core::function_seam::{FunctionProjectContext, FunctionQueryExecutor};
use oxy_custom_apps::read_only_sql::{is_read_only_sql, wrap_with_limit};
use oxy_workspace_runtime::typed_stream::typed_stream_to_json_objects;
use serde_json::Value as JsonValue;
use uuid::Uuid;

/// Execute read-only SQL for an Oxy Function's `ctx.query`, returning the
/// rows as JSON objects capped at `max_rows`. Shares the read-only gate and
/// outer-LIMIT wrap with the custom-app `/query` endpoint so the safety
/// rules can't drift between the two call sites. Errors are returned as
/// human-readable strings (the function runtime surfaces them to the isolate
/// as a rejected promise).
pub(crate) async fn execute_function_query(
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
/// `oxy_app_core::function_seam::FunctionQueryExecutor`.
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
        role: Option<entity::workspace_members::WorkspaceRole>,
    ) -> Result<Arc<dyn FunctionProjectContext>, ()> {
        // The row the caller already read stands in for the revision lookup.
        oxy_workspace_runtime::custom_apps_gates::build_project_context_with_fresh_workspace(
            workspace, user_id, project_id, role, &self.host,
        )
        .await
        .map(|ctx| {
            Arc::new(super::function_context::OxyFunctionContext::new(
                ctx,
                self.airway.clone(),
            )) as Arc<dyn FunctionProjectContext>
        })
        .map_err(|_| ())
    }
}
