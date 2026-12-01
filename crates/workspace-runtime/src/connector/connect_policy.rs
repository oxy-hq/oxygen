//! [`ConnectPolicy`]: how a metric-tree executor connects off the request's
//! task (depth E10); [`ConnectPorts`]: what any connect draws on from the
//! host (depth G5b).

use std::sync::Arc;

use agentic_connector::{DatabaseConnector, LocalDuckDb};
use entity::workspace_members::WorkspaceRole;
use oxy_config::workspace_source::WorkspaceSource;
use oxy_shared::errors::OxyError;

use super::build_connector_for_db;
use crate::airhouse_pool::ceiling::PoolCeiling;

/// What a connect draws on from the host (depth G5b): the process's Airhouse
/// connection budget (depth E10) and its local-directory DuckDB pool. Both are
/// required; a surface with a `RuntimeHost` takes them from
/// `RuntimeHost::connect_ports`, one without from `AppState`
/// (`local_duckdb`) and the deployment's `BootConfig` (the ceiling). `Copy`,
/// like the ceiling it replaced as a parameter: the pool is the process's.
#[derive(Clone, Copy)]
pub struct ConnectPorts {
    pub ceiling: PoolCeiling,
    pub local_duckdb: &'static dyn LocalDuckDb,
}

impl std::fmt::Debug for ConnectPorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectPorts")
            .field("ceiling", &self.ceiling)
            .finish_non_exhaustive()
    }
}

/// How a metric-tree executor connects off the request's task (depth E10):
/// whether it holds writes (a blocking thread cannot read
/// `write_hold::active()`, so the hold is captured on the request's task), and
/// what its connects draw on ([`ConnectPorts`]).
#[derive(Clone, Copy, Debug)]
pub struct ConnectPolicy {
    pub holds_writes: bool,
    pub ports: ConnectPorts,
}

impl ConnectPolicy {
    pub fn new(holds_writes: bool, ports: ConnectPorts) -> Self {
        Self {
            holds_writes,
            ports,
        }
    }

    /// [`build_connector_for_db`] under this policy's ports. The caller
    /// still applies the hold (`write_hold::hold_if`), as it did before.
    pub async fn build_connector_for_db(
        &self,
        workspace_manager: &dyn WorkspaceSource,
        db_name: &str,
        subject: Option<uuid::Uuid>,
        role: Option<WorkspaceRole>,
    ) -> Result<Arc<dyn DatabaseConnector>, OxyError> {
        build_connector_for_db(workspace_manager, db_name, subject, role, self.ports).await
    }
}
