//! The workspace runtime's metric-tree constructors as this surface uses them.
//!
//! Every Airhouse connect takes the process's connection ceiling as a
//! required value (depth E10). These handlers hold no `RuntimeHost`, so the
//! ceiling comes from the deployment's `BootConfig` here, once, and the call
//! sites keep the shape they had.

use entity::workspace_members::WorkspaceRole;
use oxy::adapters::workspace::manager::WorkspaceManager;
use oxy::config::ReadOnly;
use oxy_workspace_runtime::airhouse_pool::ceiling::PoolCeiling;
use oxy_workspace_runtime::connector::ConnectPolicy;
use oxy_workspace_runtime::metric_tree_runner::OxyMetricTreeRunner;
use uuid::Uuid;

/// The process's Airhouse connection ceiling.
fn ceiling() -> PoolCeiling {
    oxy_app_core::config::BootConfig::current()
        .airhouse_pool
        .ceiling()
}

/// `OxyMetricTreeRunner::new` under the ceiling.
pub(crate) fn metric_tree_runner(
    workspace_manager: WorkspaceManager<ReadOnly>,
    user_id: Uuid,
    role: WorkspaceRole,
) -> OxyMetricTreeRunner {
    OxyMetricTreeRunner::new(workspace_manager, user_id, role, ceiling())
}

/// A metric-tree executor's connect policy for this request: its write hold,
/// read on the request's task, and the ceiling.
pub(crate) fn connect_now() -> ConnectPolicy {
    ConnectPolicy::new(oxy_workspace_runtime::write_hold::active(), ceiling())
}
