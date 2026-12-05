//! `GET /admin/orgs/{org_id}/detail`.

use std::collections::HashMap;

use super::dto::{AdminOrgDetail, OrgUserSummary, OrgWorkspaceSummary};
use super::list::lookup_partners_for_orgs;
use super::support::internal;
use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use entity::workspaces::WorkspaceStatus;
use entity::{org_members, organizations, users, workspaces};
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_platform::db::establish_connection;
use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder};
use uuid::Uuid;

use oxy_access::staff::admin_scope::AdminScope;

pub async fn get_org_detail(
    AuthenticatedUserExtractor(_): AuthenticatedUserExtractor,
    scope: AdminScope,
    Path(org_id): Path<Uuid>,
) -> Result<Json<AdminOrgDetail>, StatusCode> {
    let db = establish_connection().await.map_err(internal)?;
    // Scope: a bounded grant must not reach this org. See `AdminScope`.
    scope.require(org_id)?;
    let org = organizations::Entity::find_by_id(org_id)
        .one(&db)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;

    let member_count = org_members::Entity::find()
        .filter(org_members::Column::OrgId.eq(org.id))
        .count(&db)
        .await
        .map_err(internal)? as i64;
    let workspace_count = workspaces::Entity::find()
        .filter(workspaces::Column::OrgId.eq(org.id))
        .count(&db)
        .await
        .map_err(internal)? as i64;

    let owners = load_owners(&db, org.id).await.map_err(internal)?;
    let owner_email = owners.first().map(|u| u.email.clone());
    let ws_list = load_workspace_summaries(&db, org.id)
        .await
        .map_err(internal)?;
    let partner = lookup_partners_for_orgs(&db, &[org.id])
        .await
        .map_err(internal)?
        .remove(&org.id);

    Ok(Json(AdminOrgDetail {
        id: org.id,
        name: org.name,
        slug: org.slug,
        created_at: org.created_at.to_rfc3339(),
        updated_at: org.updated_at.to_rfc3339(),
        member_count,
        workspace_count,
        owner_email,
        owners,
        workspaces: ws_list,
        partner,
    }))
}

pub(super) async fn load_owners(
    db: &sea_orm::DatabaseConnection,
    org_id: Uuid,
) -> Result<Vec<OrgUserSummary>, sea_orm::DbErr> {
    let memberships = org_members::Entity::find()
        .filter(org_members::Column::OrgId.eq(org_id))
        .order_by_asc(org_members::Column::CreatedAt)
        .all(db)
        .await?;

    // Batch the user lookups into a single query instead of one per row.
    let user_ids: Vec<Uuid> = memberships.iter().map(|m| m.user_id).collect();
    let users_by_id: HashMap<Uuid, users::Model> = users::Entity::find()
        .filter(users::Column::Id.is_in(user_ids))
        .all(db)
        .await?
        .into_iter()
        .map(|u| (u.id, u))
        .collect();

    let mut out = Vec::with_capacity(memberships.len());
    for m in memberships {
        if let Some(u) = users_by_id.get(&m.user_id) {
            out.push(OrgUserSummary {
                user_id: u.id,
                email: u.label().to_string(),
                name: u.name.clone(),
                role: m.role.as_str().to_string(),
            });
        }
    }
    Ok(out)
}

pub(super) async fn load_workspace_summaries(
    db: &sea_orm::DatabaseConnection,
    org_id: Uuid,
) -> Result<Vec<OrgWorkspaceSummary>, sea_orm::DbErr> {
    let rows = workspaces::Entity::find()
        .filter(workspaces::Column::OrgId.eq(org_id))
        .order_by_desc(workspaces::Column::CreatedAt)
        .all(db)
        .await?;
    Ok(rows
        .into_iter()
        .map(|w| OrgWorkspaceSummary {
            id: w.id,
            name: w.name,
            status: status_label(&w.status),
            created_at: w.created_at.to_rfc3339(),
        })
        .collect())
}

pub(super) fn status_label(status: &WorkspaceStatus) -> String {
    match status {
        WorkspaceStatus::Ready => "ready".to_string(),
        WorkspaceStatus::Cloning => "cloning".to_string(),
        WorkspaceStatus::Failed => "failed".to_string(),
        WorkspaceStatus::NotOxyProject => "not_oxy_project".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_label_covers_all_variants() {
        assert_eq!(status_label(&WorkspaceStatus::Ready), "ready");
        assert_eq!(status_label(&WorkspaceStatus::Cloning), "cloning");
        assert_eq!(status_label(&WorkspaceStatus::Failed), "failed");
        assert_eq!(
            status_label(&WorkspaceStatus::NotOxyProject),
            "not_oxy_project"
        );
    }
}
