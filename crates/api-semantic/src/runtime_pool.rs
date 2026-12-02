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

/// The scan inputs with the local DuckDB pool beside them (depth G5b): what a
/// handler that runs SQL takes, re-exported with the wrapper so it names one
/// module.
pub(crate) type ScanAndPool = WithLocalDuckDb<crate::ScanInputs>;
/// The local DuckDB pool beside a handler's extractor (`oxy_workspace_request::WithState`, domain S3).
pub(crate) type WithLocalDuckDb<E> =
    oxy_workspace_request::WithState<E, &'static dyn agentic_connector::LocalDuckDb>;
pub(crate) use oxy_workspace_request::WithState;

/// What this surface's connects draw on: the process's Airhouse ceiling, from
/// the deployment's `BootConfig`, and the local DuckDB pool the handler took
/// from router state (`WithLocalDuckDb`, depth G5b).
pub(crate) fn connect_ports(
    local_duckdb: &'static dyn agentic_connector::LocalDuckDb,
) -> oxy_workspace_runtime::connector::ConnectPorts {
    oxy_workspace_runtime::connector::ConnectPorts {
        ceiling: oxy_app_core::config::BootConfig::current()
            .airhouse_pool
            .ceiling(),
        local_duckdb,
    }
}

/// `oxy_workspace_runtime::sql_exec::run_via_agentic_connector` under the
/// ceiling and the pool, over the read-only manager the semantic handlers hold
/// (no disk).
pub(crate) async fn run_via_agentic_connector(
    workspace_manager: &WorkspaceManager<ReadOnly>,
    user_id: Uuid,
    role: WorkspaceRole,
    payload: &SQLParams,
    local_duckdb: &'static dyn agentic_connector::LocalDuckDb,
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
