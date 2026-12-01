//! The platform's side of the graph cores' execution seam
//! ([`oxy_world_model::graph::GraphWarehouse`]): the connector the platform
//! builds for every Dev Portal query, scoped to the caller.

use std::sync::Arc;

use agentic_connector::DatabaseConnector;
use async_trait::async_trait;
use entity::workspace_members::WorkspaceRole;
use oxy::adapters::workspace::manager::WorkspaceManager;
use oxy::config::DiskSlot;
use oxy_config::workspace_source::{WorkingCopySource, WorkspaceSource};
use oxy_world_model::graph::{GraphConnection, GraphWarehouse};
use uuid::Uuid;

use crate::runtime_pool::{build_connector, run_via_agentic_connector, run_with_connector};
use oxy_workspace_runtime::sql_exec::{SQLParams, SemanticQueryResponse};

/// The workspace a [`WorkspaceWarehouse`] reads, as the read port: the
/// graph handlers' read-only manager, or a custom app's context's working copy
/// (`OxyProjectContext::workspace_source`, depth G5b).
pub trait WarehouseWorkspace: Send + Sync + 'static {
    fn source(&self) -> &dyn WorkspaceSource;
}

impl<S> WarehouseWorkspace for WorkspaceManager<S>
where
    S: DiskSlot + Send + Sync + 'static,
    WorkspaceManager<S>: WorkspaceSource,
{
    fn source(&self) -> &dyn WorkspaceSource {
        self
    }
}

impl WarehouseWorkspace for Arc<dyn WorkingCopySource> {
    fn source(&self) -> &dyn WorkspaceSource {
        &**self
    }
}

/// A workspace's warehouses as one caller reaches them: the same builder,
/// subject and role, and preview hold as the IDE's query endpoints.
pub struct WorkspaceWarehouse<W: WarehouseWorkspace> {
    pub workspace_manager: W,
    pub user_id: Uuid,
    pub role: WorkspaceRole,
    /// The local DuckDB pool its connects draw on (depth G5b).
    pub local_duckdb: &'static dyn oxy_workspace_runtime::runtime_host::LocalDuckDb,
}

impl<W: WarehouseWorkspace> WorkspaceWarehouse<W> {
    /// The warehouse `user_id` reaches as `role`, connecting through
    /// `local_duckdb` for a local DuckDB database.
    pub fn new(
        workspace_manager: W,
        user_id: Uuid,
        role: WorkspaceRole,
        local_duckdb: &'static dyn oxy_workspace_runtime::runtime_host::LocalDuckDb,
    ) -> Self {
        Self {
            workspace_manager,
            user_id,
            role,
            local_duckdb,
        }
    }
}

#[async_trait]
impl<W: WarehouseWorkspace> GraphWarehouse for WorkspaceWarehouse<W> {
    async fn query(&self, database: &str, sql: String) -> Result<Vec<Vec<String>>, String> {
        let payload = SQLParams {
            sql,
            database: database.to_string(),
            filters: None,
            connections: None,
            result_format: None,
            untyped: false,
        };
        match run_via_agentic_connector(
            self.workspace_manager.source(),
            self.user_id,
            self.role.clone(),
            &payload,
            self.local_duckdb,
        )
        .await
        {
            Ok(SemanticQueryResponse::Json(rows)) => Ok(rows),
            // No `result_format` asks for JSON; anything else is not rows.
            Ok(_) => Err("the warehouse answered in a format the graph does not read".into()),
            Err(e) => Err(e.debug_string()),
        }
    }

    async fn connect(&self, database: &str) -> Result<Arc<dyn GraphConnection>, String> {
        build_connector(
            self.workspace_manager.source(),
            self.user_id,
            self.role.clone(),
            database,
            self.local_duckdb,
        )
        .await
        .map(|connector| Arc::new(Connection(connector)) as Arc<dyn GraphConnection>)
        .map_err(|e| e.to_string())
    }
}

struct Connection(Arc<dyn DatabaseConnector>);

#[async_trait]
impl GraphConnection for Connection {
    async fn rows(&self, sql: &str) -> Vec<Vec<String>> {
        run_with_connector(&self.0, sql).await
    }
}
