//! The workspace runtime's Airhouse-drawing calls as this surface makes them.
//!
//! Every Airhouse connect takes the process's connection ceiling as a
//! required value (depth E10). This surface holds no `RuntimeHost`, so it
//! reads the ceiling from the deployment's `BootConfig` here, once, and its
//! call sites keep the shape they had.

use std::sync::Arc;

use agentic_connector::DatabaseConnector;
use agentic_connector::LocalDuckDb;
use entity::workspace_members::WorkspaceRole;
use oxy_config::workspace_source::WorkspaceSource;
use oxy_shared::airhouse_pool::PoolCeiling;
use oxy_shared::errors::OxyError;
use oxy_workspace_runtime::connector::{ConnectPolicy, ConnectPorts};
/// The graph handlers' scan inputs with the local DuckDB pool beside them
/// (depth G5b), re-exported with their parts so a handler names one module.
pub(crate) type ScanAndPool = WithLocalDuckDb<ScanInputs>;
pub(crate) use oxy::adapters::workspace::extract::ScanInputs;
/// The local DuckDB pool beside a handler's extractor (`oxy_workspace_request::WithState`, domain S3).
pub(crate) type WithLocalDuckDb<E> =
    oxy_workspace_request::WithState<E, &'static dyn agentic_connector::LocalDuckDb>;
pub(crate) use oxy_workspace_request::WithState;
// The graph handlers' other request-context extractors, so their imports
// stay one group.
pub(crate) use oxy_shared::request_path::WorkspacePath;
pub(crate) use oxy_workspace_request::{SemanticEngineCacheCtx, SemanticLayerCacheCtx};
pub(crate) use oxy_workspace_runtime::sql_exec::run_with_connector;
use oxy_workspace_runtime::sql_exec::{SQLParams, SemanticQueryResponse, SqlExecuteError};
use uuid::Uuid;

/// The process's Airhouse connection ceiling.
pub(crate) fn ceiling() -> PoolCeiling {
    oxy_app_core::config::BootConfig::current()
        .airhouse_pool
        .ceiling()
}

/// What this surface's connects draw on: the ceiling, and the local DuckDB
/// pool the handler took from router state (`WithLocalDuckDb`, or
/// `WorldModelState::runtime` on the customer-app twins; depth G5b).
fn connect_ports(local_duckdb: &'static dyn LocalDuckDb) -> ConnectPorts {
    ConnectPorts {
        ceiling: ceiling(),
        local_duckdb,
    }
}

/// The metric-tree executor's connect policy for this request: its write
/// hold, read on the request's task, the ceiling and the pool.
pub(crate) fn connect_now(local_duckdb: &'static dyn LocalDuckDb) -> ConnectPolicy {
    ConnectPolicy::new(
        oxy_workspace_runtime::write_hold::active(),
        connect_ports(local_duckdb),
    )
}

/// `oxy_workspace_runtime::sql_exec::build_connector` under the ceiling and the pool.
pub(crate) async fn build_connector(
    workspace_manager: &dyn WorkspaceSource,
    user_id: Uuid,
    role: WorkspaceRole,
    database: &str,
    local_duckdb: &'static dyn LocalDuckDb,
) -> Result<Arc<dyn DatabaseConnector>, OxyError> {
    oxy_workspace_runtime::sql_exec::build_connector(
        workspace_manager,
        user_id,
        role,
        database,
        connect_ports(local_duckdb),
    )
    .await
}

/// `oxy_workspace_runtime::sql_exec::run_via_agentic_connector` under the
/// ceiling.
pub(crate) async fn run_via_agentic_connector(
    workspace_manager: &dyn WorkspaceSource,
    user_id: Uuid,
    role: WorkspaceRole,
    payload: &SQLParams,
    local_duckdb: &'static dyn LocalDuckDb,
) -> Result<SemanticQueryResponse, SqlExecuteError> {
    oxy_workspace_runtime::sql_exec::run_via_agentic_connector(
        workspace_manager,
        user_id,
        role,
        payload,
        connect_ports(local_duckdb),
    )
    .await
}
