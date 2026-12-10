//! Workspace health's reads that other contexts take through their own driven
//! ports, over `oxy-workspace-health`. The one place they meet: the caller
//! never names the health crate (domain backlog, `oxy-api-tenancy ->
//! oxy-workspace-health`).

use std::sync::Arc;

use async_trait::async_trait;
use oxy_api_tenancy::partner_console::ports::HealthRollup;
use sea_orm::{DatabaseConnection, DbErr};
use serde_json::value::RawValue;
use uuid::Uuid;

/// [`HealthRollup`] over [`oxy_workspace_health::health_rollup`]: the rows the
/// admin console serves, scoped to the partner's workspaces and serialized
/// exactly as the handler used to serialize them.
pub struct WorkspaceHealthRollup;

#[async_trait]
impl HealthRollup for WorkspaceHealthRollup {
    async fn rollup(
        &self,
        db: &DatabaseConnection,
        workspace_ids: &[Uuid],
    ) -> Result<Box<RawValue>, DbErr> {
        let rows = oxy_workspace_health::health_rollup(db, Some(workspace_ids)).await?;
        serde_json::value::to_raw_value(&rows).map_err(|e| DbErr::Custom(e.to_string()))
    }
}

/// The partner console's [`HealthRollup`].
pub fn health_rollup() -> Arc<dyn HealthRollup> {
    Arc::new(WorkspaceHealthRollup)
}
