//! `oxy-api-custom-apps-build-checks`' port
//! ([`oxy_api_custom_apps_build_checks::ports::BuildChecksWorkspaces`]) over
//! the workspace runtime: the advisory notes open the app's workspace as the
//! drivers do (`driver_ctx::build_workspace_ctx`), for its model.

use std::sync::Arc;

use oxy_api_custom_apps_build_checks::ports::{BuildChecksWorkspaces, OpenedWorkspace};
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// [`BuildChecksWorkspaces`] over `driver_ctx::build_workspace_ctx`.
pub struct BuildChecksWorkspacesAdapter {
    host: RuntimeHost,
}

impl BuildChecksWorkspacesAdapter {
    /// The port over the runtime host the notes' contexts are built with.
    pub fn port(host: RuntimeHost) -> Arc<dyn BuildChecksWorkspaces> {
        Arc::new(Self { host })
    }
}

#[async_trait::async_trait]
impl BuildChecksWorkspaces for BuildChecksWorkspacesAdapter {
    async fn open(&self, db: &DatabaseConnection, workspace_id: Uuid) -> Option<OpenedWorkspace> {
        let ctx =
            oxy_workspace_runtime::driver_ctx::build_workspace_ctx(workspace_id, db, &self.host)
                .await?;
        let workspace_id = agentic_runtime::platform::ProjectContext::workspace_id(&*ctx);
        Some(OpenedWorkspace {
            models: ctx,
            workspace_id,
        })
    }
}
