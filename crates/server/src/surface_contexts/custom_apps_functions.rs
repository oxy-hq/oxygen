//! `oxy-api-custom-apps-functions`' port
//! [`SandboxCompanies`](oxy_api_custom_apps_functions::custom_apps_functions::host::SandboxCompanies)
//! over the previews registry: the QuickBooks sandbox companies a
//! provider-sandbox `ctx.fetch` may reach are the realm ids of the workspace's
//! registered preview sources (`oxy_previews::sources`).

use std::sync::Arc;

use oxy_api_custom_apps_functions::custom_apps_functions::host::SandboxCompanies;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// [`SandboxCompanies`] over `workspace_preview_sources`.
pub struct SandboxCompaniesAdapter;

impl SandboxCompaniesAdapter {
    /// The port.
    pub fn port() -> Arc<dyn SandboxCompanies> {
        Arc::new(Self)
    }
}

#[async_trait::async_trait]
impl SandboxCompanies for SandboxCompaniesAdapter {
    async fn registered(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<Vec<String>, String> {
        oxy_previews::sources::list(db, workspace_id)
            .await
            .map(|items| items.into_iter().map(|i| i.overrides.realm_id).collect())
            .map_err(|e| e.to_string())
    }
}
