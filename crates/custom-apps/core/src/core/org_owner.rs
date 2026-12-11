//! The org owner a run with no invoking person acts as.

use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use uuid::Uuid;

/// Identity/actor of a queued run: the org owner (apps have no owner; a
/// scheduled run has no invoking user). Threads into build_project_context
/// (Airhouse role), `ctx.user.id`, and the `set_app_secret` created_by
/// (non-null FK).
pub async fn org_owner(db: &sea_orm::DatabaseConnection, org_id: Uuid) -> Result<Uuid, String> {
    entity::org_members::Entity::find()
        .filter(entity::org_members::Column::OrgId.eq(org_id))
        .filter(entity::org_members::Column::Role.eq(entity::org_members::OrgRole::Owner))
        .one(db)
        .await
        .map_err(|e| format!("org owner lookup failed: {e}"))?
        .map(|owner| owner.user_id)
        .ok_or_else(|| format!("no owner for org {org_id}"))
}
