//! The workspace runtime's SQL execute as this surface makes it.
//!
//! Every Airhouse connect takes the process's connection ceiling as a
//! required value (depth E10). The semantic handlers hold no `RuntimeHost`, so
//! the ceiling comes from the deployment's `BootConfig` here, once, and the
//! call sites keep the shape they had. The rest of `sql_exec` is re-exported
//! so the handlers name one module.

use entity::workspace_members::WorkspaceRole;
use oxy::adapters::workspace::manager::WorkspaceManager;
use oxy::config::ReadOnly;
pub(crate) use oxy_workspace_runtime::sql_exec::{
    ResultFormat, SQLParams, SemanticQueryResponse, SqlExecuteError,
};
use uuid::Uuid;

/// `oxy_workspace_runtime::sql_exec::run_via_agentic_connector` under the
/// ceiling, over the read-only manager the semantic handlers hold (no disk).
pub(crate) async fn run_via_agentic_connector(
    workspace_manager: &WorkspaceManager<ReadOnly>,
    user_id: Uuid,
    role: WorkspaceRole,
    payload: &SQLParams,
) -> Result<SemanticQueryResponse, SqlExecuteError> {
    oxy_workspace_runtime::sql_exec::run_via_agentic_connector(
        workspace_manager,
        user_id,
        role,
        payload,
        oxy_app_core::config::BootConfig::current()
            .airhouse_pool
            .ceiling(),
    )
    .await
}
