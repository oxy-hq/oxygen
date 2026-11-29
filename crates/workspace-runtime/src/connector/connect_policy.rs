//! [`ConnectPolicy`]: how a metric-tree executor connects off the request's
//! task (depth E10).

use std::sync::Arc;

use agentic_connector::DatabaseConnector;
use entity::workspace_members::WorkspaceRole;
use oxy::adapters::workspace::manager::WorkspaceManager;
use oxy::config::{ConfigManager, DiskSlot, ResolveWorkspaceFile};
use oxy_shared::errors::OxyError;

use super::build_connector_for_db;
use crate::airhouse_pool::ceiling::PoolCeiling;

/// How a metric-tree executor connects off the request's task (depth E10):
/// whether it holds writes (a blocking thread cannot read
/// `write_hold::active()`, so the hold is captured on the request's task), and
/// the Airhouse connection budget its connects draw on.
#[derive(Clone, Copy, Debug)]
pub struct ConnectPolicy {
    pub holds_writes: bool,
    pub ceiling: PoolCeiling,
}

impl ConnectPolicy {
    pub fn new(holds_writes: bool, ceiling: PoolCeiling) -> Self {
        Self {
            holds_writes,
            ceiling,
        }
    }

    /// [`build_connector_for_db`] under this policy's ceiling. The caller
    /// still applies the hold (`write_hold::hold_if`), as it did before.
    pub async fn build_connector_for_db<S: DiskSlot>(
        &self,
        workspace_manager: &WorkspaceManager<S>,
        db_name: &str,
        subject: Option<uuid::Uuid>,
        role: Option<WorkspaceRole>,
    ) -> Result<Arc<dyn DatabaseConnector>, OxyError>
    where
        ConfigManager<S>: ResolveWorkspaceFile,
    {
        build_connector_for_db(workspace_manager, db_name, subject, role, self.ceiling).await
    }
}
