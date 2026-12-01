//! The workspace runtime's metric-tree constructors as this surface uses them.
//!
//! Every Airhouse connect takes the process's connection ceiling as a
//! required value (depth E10). These handlers hold no `RuntimeHost`, so the
//! ceiling comes from the deployment's `BootConfig` here, once, and the call
//! sites keep the shape they had. The local DuckDB pool (depth G5b) comes from
//! router state: each handler takes it through `WithLocalDuckDb` and hands it
//! here.

use entity::workspace_members::WorkspaceRole;
use oxy::adapters::workspace::manager::WorkspaceManager;
use oxy::config::ReadOnly;
use oxy_workspace_runtime::airhouse_pool::ceiling::PoolCeiling;
use oxy_workspace_runtime::connector::{ConnectPolicy, ConnectPorts};
use oxy_workspace_runtime::metric_tree_runner::OxyMetricTreeRunner;
use oxy_workspace_runtime::runtime_host::LocalDuckDb;
use uuid::Uuid;

/// The process's Airhouse connection ceiling.
fn ceiling() -> PoolCeiling {
    oxy_app_core::config::BootConfig::current()
        .airhouse_pool
        .ceiling()
}

/// What this surface's connects draw on: the ceiling, and the local DuckDB
/// pool the handler took from router state (`WithLocalDuckDb`, depth G5b).
fn connect_ports(local_duckdb: &'static dyn LocalDuckDb) -> ConnectPorts {
    ConnectPorts {
        ceiling: ceiling(),
        local_duckdb,
    }
}

/// `OxyMetricTreeRunner::new` under the ceiling and the pool.
pub(crate) fn metric_tree_runner(
    workspace_manager: WorkspaceManager<ReadOnly>,
    user_id: Uuid,
    role: WorkspaceRole,
    local_duckdb: &'static dyn LocalDuckDb,
) -> OxyMetricTreeRunner {
    OxyMetricTreeRunner::new(
        std::sync::Arc::new(workspace_manager),
        user_id,
        role,
        connect_ports(local_duckdb),
    )
}

/// A metric-tree executor's connect policy for this request: its write hold,
/// read on the request's task, the ceiling and the pool.
pub(crate) fn connect_now(local_duckdb: &'static dyn LocalDuckDb) -> ConnectPolicy {
    ConnectPolicy::new(
        oxy_workspace_runtime::write_hold::active(),
        connect_ports(local_duckdb),
    )
}

/// The ports a [`ProjectionExec`](oxy_workspace_runtime::metric_tree_exec::ProjectionExec)
/// connects through.
pub(crate) fn projection_ports(local_duckdb: &'static dyn LocalDuckDb) -> ConnectPorts {
    connect_ports(local_duckdb)
}
