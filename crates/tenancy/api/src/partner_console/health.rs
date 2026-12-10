//! Workspace health for a partner's managed clients — the scoped read of the
//! admin cross-tenant health rollup, filtered to the workspaces in the orgs this
//! partner manages. Read-only; the same persisted sweep state, same worst-first
//! ordering, just its subtree.

use std::sync::Arc;

use axum::http::StatusCode;
use axum::{Extension, Json};
use entity::prelude::Workspaces;
use entity::workspaces;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde_json::value::RawValue;
use uuid::Uuid;

use super::{db, internal};
use crate::partner_console::partner_context::PartnerActor;
use crate::partner_console::ports::HealthRollup;
use oxy_access::partner_authz::PartnerCapability;

/// `GET /partners/{id}/health` — health across the partner's managed clients'
/// workspaces, worst-first. Gated on `manage_apps` (the app/data plane the health
/// signal is about); the org set is the partner's own, so no per-org scope probe.
/// The rows are workspace health's, read through the [`HealthRollup`] port.
pub async fn list_health(
    actor: PartnerActor,
    Extension(health): Extension<Arc<dyn HealthRollup>>,
) -> Result<Json<Box<RawValue>>, StatusCode> {
    actor.require(PartnerCapability::ManageApps)?;
    let db = db().await?;

    // Every operator reaches all the partner's managed clients.
    let managed = &actor.0.org_ids;
    if managed.is_empty() {
        return Ok(Json(empty_rows()));
    }
    let workspace_ids: Vec<Uuid> = Workspaces::find()
        .filter(workspaces::Column::OrgId.is_in(managed.clone()))
        .all(&db)
        .await
        .map_err(internal("load workspaces"))?
        .into_iter()
        .map(|w| w.id)
        .collect();

    let rows = health
        .rollup(&db, &workspace_ids)
        .await
        .map_err(internal("health rollup"))?;
    Ok(Json(rows))
}

/// `[]`, the body for a partner with no managed clients.
fn empty_rows() -> Box<RawValue> {
    RawValue::from_string("[]".to_string()).expect("`[]` is valid JSON")
}
