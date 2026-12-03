//! `oxy-api-documents`' port ([`oxy_api_documents::DocumentWorkspaces`]) over
//! the workspace runtime's custom-app gate: the ask's document agent opens its
//! workspace the way a custom app's caller does.

use std::sync::Arc;

use oxy_api_documents::{DocumentWorkspace, DocumentWorkspaces};
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use uuid::Uuid;

/// [`DocumentWorkspaces`] over `custom_apps_gates::build_project_context`.
pub struct DocumentWorkspacesAdapter {
    host: RuntimeHost,
}

impl DocumentWorkspacesAdapter {
    /// The port over the router's runtime ports.
    pub fn port(ports: &oxy_app_core::sub_states::RuntimePorts) -> Arc<dyn DocumentWorkspaces> {
        Arc::new(Self {
            host: super::host_of(ports),
        })
    }
}

#[async_trait::async_trait]
impl DocumentWorkspaces for DocumentWorkspacesAdapter {
    async fn open(
        &self,
        workspace: &entity::workspaces::Model,
        caller: Uuid,
    ) -> Result<DocumentWorkspace, axum::http::StatusCode> {
        let ctx = oxy_workspace_runtime::custom_apps_gates::build_project_context(
            workspace,
            caller,
            workspace.id,
            &self.host,
        )
        .await
        .map_err(|resp| resp.status())?;
        let ctx = Arc::new(ctx);
        Ok(DocumentWorkspace {
            source: ctx.workspace_source(),
            platform: ctx,
        })
    }
}
