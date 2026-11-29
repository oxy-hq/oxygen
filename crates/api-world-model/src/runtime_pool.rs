//! The workspace runtime's Airhouse-drawing calls as this surface makes them.
//!
//! Every Airhouse connect takes the process's connection ceiling as a
//! required value (depth E10). This surface holds no `RuntimeHost`, so it
//! reads the ceiling from the deployment's `BootConfig` here, once, and its
//! call sites keep the shape they had.

use std::sync::Arc;

use agentic_connector::DatabaseConnector;
use entity::workspace_members::WorkspaceRole;
use oxy::adapters::workspace::manager::WorkspaceManager;
use oxy::config::{ConfigManager, DiskSlot, ResolveWorkspaceFile};
use oxy_shared::errors::OxyError;
use oxy_workspace_runtime::airhouse_pool::ceiling::PoolCeiling;
use oxy_workspace_runtime::connector::ConnectPolicy;
pub(crate) use oxy_workspace_runtime::sql_exec::run_with_connector;
use oxy_workspace_runtime::sql_exec::{SQLParams, SemanticQueryResponse, SqlExecuteError};
use uuid::Uuid;

/// The process's Airhouse connection ceiling.
pub(crate) fn ceiling() -> PoolCeiling {
    oxy_app_core::config::BootConfig::current()
        .airhouse_pool
        .ceiling()
}

/// The metric-tree executor's connect policy for this request: its write
/// hold, read on the request's task, and the ceiling.
pub(crate) fn connect_now() -> ConnectPolicy {
    ConnectPolicy::new(oxy_workspace_runtime::write_hold::active(), ceiling())
}

/// `oxy_workspace_runtime::sql_exec::build_connector` under the ceiling.
pub(crate) async fn build_connector<S: DiskSlot>(
    workspace_manager: &WorkspaceManager<S>,
    user_id: Uuid,
    role: WorkspaceRole,
    database: &str,
) -> Result<Arc<dyn DatabaseConnector>, OxyError>
where
    ConfigManager<S>: ResolveWorkspaceFile,
{
    oxy_workspace_runtime::sql_exec::build_connector(
        workspace_manager,
        user_id,
        role,
        database,
        ceiling(),
    )
    .await
}

/// `oxy_workspace_runtime::sql_exec::run_via_agentic_connector` under the
/// ceiling.
pub(crate) async fn run_via_agentic_connector<S: DiskSlot>(
    workspace_manager: &WorkspaceManager<S>,
    user_id: Uuid,
    role: WorkspaceRole,
    payload: &SQLParams,
) -> Result<SemanticQueryResponse, SqlExecuteError>
where
    ConfigManager<S>: ResolveWorkspaceFile,
{
    oxy_workspace_runtime::sql_exec::run_via_agentic_connector(
        workspace_manager,
        user_id,
        role,
        payload,
        ceiling(),
    )
    .await
}
