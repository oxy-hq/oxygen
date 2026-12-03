//! The one production implementation of the workspace SQL port
//! ([`oxy_workspace_request::WorkspaceSql`], domain S3-1): the workspace
//! runtime's connector builder and Dev Portal SQL execute, with the ports a
//! connect draws on captured here so a surface never carries them.
//!
//! The execute's wire types exist twice until the runtime is re-tiered
//! (S3-7): the port's, and the runtime's that `sql_exec` and `sql_http` take
//! and return. `execute` translates field for field between them; the
//! runtime's status mapping and its logging stay where they are.
//!
//! It lives in `oxy-server` because the workspace runtime is still a domain
//! crate (`t2`) and may not name `oxy-workspace-request`; when it moves to
//! `t3` (S3-7) this adapter may move beside the builder. Test crates
//! `#[path]`-include this file, so a test state carries the same port
//! production does.

use std::sync::Arc;

use agentic_connector::DatabaseConnector;
use axum::extract;
use entity::workspace_members::WorkspaceRole;
use oxy_config::workspace_source::WorkspaceSource;
use oxy_shared::errors::OxyError;
use oxy_workspace_request::{
    ResultFormat, SQLParams, SemanticQueryResponse, SqlCaller, SqlErrorResponse, SqlExecuteError,
    SqlFailure, WorkspaceSql,
};
use oxy_workspace_runtime::connector::ConnectPorts;
use oxy_workspace_runtime::{sql_exec, sql_http};
use uuid::Uuid;

/// [`WorkspaceSql`] over `oxy_workspace_runtime::connector::build_connector_for_db`.
pub struct WorkspaceSqlAdapter {
    ports: ConnectPorts,
}

impl WorkspaceSqlAdapter {
    /// The port over the process's Airhouse budget (read from the boot
    /// config, as every `RuntimeHost` reads it) and `local_duckdb`.
    pub fn port(
        local_duckdb: &'static dyn agentic_connector::LocalDuckDb,
    ) -> Arc<dyn WorkspaceSql> {
        Arc::new(Self {
            ports: ConnectPorts {
                ceiling: oxy_app_core::config::BootConfig::current()
                    .airhouse_pool
                    .ceiling(),
                local_duckdb,
            },
        })
    }
}

#[async_trait::async_trait]
impl WorkspaceSql for WorkspaceSqlAdapter {
    async fn connect(
        &self,
        source: &dyn WorkspaceSource,
        database: &str,
        caller: SqlCaller,
    ) -> Result<Arc<dyn DatabaseConnector>, OxyError> {
        oxy_workspace_runtime::connector::build_connector_for_db(
            source,
            database,
            caller.subject,
            caller.role,
            self.ports,
        )
        .await
    }

    async fn execute(
        &self,
        source: &dyn WorkspaceSource,
        user_id: Uuid,
        role: WorkspaceRole,
        params: &SQLParams,
    ) -> Result<SemanticQueryResponse, SqlFailure> {
        let params = runtime_params(params);
        sql_http::execute_sql_response(source, user_id, role, &params, self.ports)
            .await
            .map(|extract::Json(response)| port_response(response))
            .map_err(|(status, extract::Json(body))| (status, extract::Json(port_error(body))))
    }

    async fn run(
        &self,
        source: &dyn WorkspaceSource,
        user_id: Uuid,
        role: WorkspaceRole,
        params: &SQLParams,
    ) -> Result<SemanticQueryResponse, SqlExecuteError> {
        let params = runtime_params(params);
        sql_exec::run_via_agentic_connector(source, user_id, role, &params, self.ports)
            .await
            .map(port_response)
            .map_err(|e| match e {
                sql_exec::SqlExecuteError::Connector(e) => SqlExecuteError::Connector(e),
                sql_exec::SqlExecuteError::Other(e) => SqlExecuteError::Other(e),
            })
    }

    async fn rows(&self, connector: &Arc<dyn DatabaseConnector>, sql: &str) -> Vec<Vec<String>> {
        sql_exec::run_with_connector(connector, sql).await
    }
}

/// The port's request as the runtime's `sql_exec` takes it.
fn runtime_params(params: &SQLParams) -> sql_exec::SQLParams {
    let SQLParams {
        sql,
        database,
        filters,
        connections,
        result_format,
        untyped,
    } = params.clone();
    sql_exec::SQLParams {
        sql,
        database,
        filters,
        connections,
        result_format: result_format.map(|format| match format {
            ResultFormat::Parquet => sql_exec::ResultFormat::Parquet,
            ResultFormat::Json => sql_exec::ResultFormat::Json,
        }),
        untyped,
    }
}

/// The runtime's response as the port answers it.
fn port_response(response: sql_exec::SemanticQueryResponse) -> SemanticQueryResponse {
    match response {
        sql_exec::SemanticQueryResponse::Json(rows) => SemanticQueryResponse::Json(rows),
        sql_exec::SemanticQueryResponse::Parquet {
            file_name,
            is_preagg,
            execution_time_ms,
            truncated,
        } => SemanticQueryResponse::Parquet {
            file_name,
            is_preagg,
            execution_time_ms,
            truncated,
        },
    }
}

/// The runtime's error body as the port answers it.
fn port_error(body: sql_http::SqlErrorResponse) -> SqlErrorResponse {
    let sql_http::SqlErrorResponse {
        message,
        code,
        detail,
        hint,
        position,
        sql,
    } = body;
    SqlErrorResponse {
        message,
        code,
        detail,
        hint,
        position,
        sql,
    }
}
