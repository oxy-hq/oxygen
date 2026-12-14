//! `oxy-api-custom-apps`' session-insights port
//! ([`oxy_api_custom_apps_serve::insights_ai::ports::InsightsWorkspaces`]) over the
//! workspace runtime: the notes, digests and answers open the app's workspace
//! as the drivers do (`driver_ctx::build_workspace_ctx`), for its model.

use std::sync::Arc;

use oxy_api_custom_apps_serve::insights_ai::ports::{InsightsWorkspaces, OpenedWorkspace};
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// [`InsightsWorkspaces`] over `driver_ctx::build_workspace_ctx`.
pub struct SessionInsightsWorkspacesAdapter {
    host: RuntimeHost,
}

impl SessionInsightsWorkspacesAdapter {
    /// The port over the runtime host the insights' contexts are built with.
    pub fn port(host: RuntimeHost) -> Arc<dyn InsightsWorkspaces> {
        Arc::new(Self { host })
    }
}

#[async_trait::async_trait]
impl InsightsWorkspaces for SessionInsightsWorkspacesAdapter {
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
