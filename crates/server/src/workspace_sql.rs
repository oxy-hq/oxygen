//! The one production implementation of the workspace SQL port
//! ([`oxy_workspace_request::WorkspaceSql`], domain S3-1): the workspace
//! runtime's connector builder and Dev Portal SQL execute, with the ports a
//! connect draws on captured here so a surface never carries them.
//!
//! The execute's wire types are `oxy-workspace-request`'s: `sql_exec` and
//! `sql_http` take and return them directly, so the adapter translates
//! nothing; the runtime's status mapping and its logging stay where they are.
//!
//! Test crates `#[path]`-include this file, so a test state carries the same
//! port production does.

use std::sync::Arc;

use agentic_connector::DatabaseConnector;
use axum::extract;
use oxy_authz::WorkspaceRole;
use oxy_config::workspace_source::WorkspaceSource;
use oxy_shared::errors::OxyError;
use oxy_workspace_request::{
    SQLParams, SemanticQueryResponse, SqlCaller, SqlExecuteError, SqlFailure, WorkspaceSql,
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
                ceiling: oxy_surface_core::config::BootConfig::current()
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
        sql_http::execute_sql_response(source, user_id, role, params, self.ports)
            .await
            .map(|extract::Json(response)| response)
    }

    async fn run(
        &self,
        source: &dyn WorkspaceSource,
        user_id: Uuid,
        role: WorkspaceRole,
        params: &SQLParams,
    ) -> Result<SemanticQueryResponse, SqlExecuteError> {
        sql_exec::run_via_agentic_connector(source, user_id, role, params, self.ports).await
    }

    async fn rows(&self, connector: &Arc<dyn DatabaseConnector>, sql: &str) -> Vec<Vec<String>> {
        sql_exec::run_with_connector(connector, sql).await
    }
}
