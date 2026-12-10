//! The partner console's driven ports: what it reads from another domain, in its
//! own terms, through an adapter `oxy-server` wires (backend-architecture.md,
//! "Calls between domains", case 3, translate).

use async_trait::async_trait;
use sea_orm::{DatabaseConnection, DbErr};
use serde_json::value::RawValue;
use uuid::Uuid;

/// The workspace-health rollup over a set of workspaces: the persisted sweep
/// state, worst-first, already serialized as the JSON array `GET
/// /partners/{id}/health` serves. Workspace health owns the rows and their
/// shape; the console only scopes them to the partner's managed clients and
/// passes them through, so it takes them as opaque JSON. Implemented in
/// `oxy-server` over `oxy_workspace_health::health_rollup`.
#[async_trait]
pub trait HealthRollup: Send + Sync {
    /// `workspace_ids` may be empty (managed orgs with no workspace yet); the
    /// answer is then `[]`.
    async fn rollup(
        &self,
        db: &DatabaseConnection,
        workspace_ids: &[Uuid],
    ) -> Result<Box<RawValue>, DbErr>;
}
