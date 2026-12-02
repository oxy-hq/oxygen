//! The one production implementation of the workspace SQL port
//! ([`oxy_workspace_request::WorkspaceSql`], domain S3-1): the workspace
//! runtime's connector builder, with the ports a connect draws on captured
//! here so a surface never carries them.
//!
//! It lives in `oxy-server` because the workspace runtime is still a domain
//! crate (`t2`) and may not name `oxy-workspace-request`; when it moves to
//! `t3` (S3-7) this adapter may move beside the builder. Test crates
//! `#[path]`-include this file, so a test state carries the same port
//! production does.

use std::sync::Arc;

use agentic_connector::DatabaseConnector;
use oxy_config::workspace_source::WorkspaceSource;
use oxy_shared::errors::OxyError;
use oxy_workspace_request::{SqlCaller, WorkspaceSql};
use oxy_workspace_runtime::connector::ConnectPorts;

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
                ceiling: oxy_app_core::config::BootConfig::current()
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
}
