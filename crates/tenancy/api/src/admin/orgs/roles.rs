//! `GET /admin/orgs/{org_id}/roles`: every role the org hands out, per person.

use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use entity::organizations;
use oxy_access::staff::admin_scope::AdminScope;
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_platform::db::establish_connection;
use oxy_tenancy::org_teams::role_map::{RoleMapDto, read_role_map};
use sea_orm::EntityTrait;
use uuid::Uuid;

use super::support::internal;

/// Who holds which org role, what it gives them on each workspace, and their
/// role on each app with the reason. Read-only, and scoped as the org's detail
/// is: a bounded grant gets the 404 a missing org gets.
pub async fn get_org_roles(
    AuthenticatedUserExtractor(_): AuthenticatedUserExtractor,
    scope: AdminScope,
    Path(org_id): Path<Uuid>,
) -> Result<Json<RoleMapDto>, StatusCode> {
    scope.require(org_id)?;
    let db = establish_connection().await.map_err(internal)?;
    organizations::Entity::find_by_id(org_id)
        .one(&db)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(read_role_map(&db, org_id).await?))
}
