//! `oxy-api-workspace-health`'s port
//! ([`oxy_api_workspace_health::ports::HealthWorkspaces`]) over the workspace
//! runtime's `driver_ctx::build_workspace_ctx`.
//!
//! Standalone (it names no sibling module), because the health tests
//! `#[path]`-include it to build an executor over the real port.

use std::sync::Arc;

use agentic_core::connector::DatabaseConnector;
use agentic_runtime::platform::PlatformContext;
use oxy_api_workspace_health::ports::{HealthWorkspace, HealthWorkspaces};
use oxy_config::workspace_source::WorkingCopySource;
use oxy_shared::errors::OxyError;
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// [`HealthWorkspaces`] over `build_workspace_ctx`.
pub struct HealthWorkspacesAdapter {
    host: RuntimeHost,
}

impl HealthWorkspacesAdapter {
    /// The port over the runtime host the health eval builds contexts with.
    pub fn port(host: RuntimeHost) -> Arc<dyn HealthWorkspaces> {
        Arc::new(Self { host })
    }
}

/// One built context, both faces of it.
struct HealthContext(Arc<OxyProjectContext>);

#[async_trait::async_trait]
impl HealthWorkspace for HealthContext {
    fn platform(&self) -> Arc<dyn PlatformContext> {
        self.0.clone()
    }

    fn source(&self) -> &dyn WorkingCopySource {
        self.0.workspace_manager()
    }

    async fn connector(&self, database: &str) -> Result<Arc<dyn DatabaseConnector>, OxyError> {
        self.0.build_connector_for(database).await
    }
}

#[async_trait::async_trait]
impl HealthWorkspaces for HealthWorkspacesAdapter {
    async fn open(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Option<Arc<dyn HealthWorkspace>> {
        let ctx =
            oxy_workspace_runtime::driver_ctx::build_workspace_ctx(workspace_id, db, &self.host)
                .await?;
        Some(Arc::new(HealthContext(ctx)))
    }
}
