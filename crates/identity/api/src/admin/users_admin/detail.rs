//! `GET /admin/users/{id}` and `…/org-memberships`: one person, as the caller's grant reaches them.

use std::collections::HashMap;

use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use chrono::Utc;
use entity::org_invitations::InviteStatus;
use entity::{app_admins, org_invitations, org_members, organizations, users, workspace_members};
use oxy_access::staff::grant_expiry;
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_platform::db::establish_connection;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
use uuid::Uuid;

use super::dto::{AdminUserDetail, UserInvitation, UserOrgMembership, UserWorkspaceMembership};
use super::page_lookups::lookup_partner_admins_in;
use super::support::internal;
use crate::admin::user_scope;

/// `GET /admin/users/{id}` — one person, as the caller's grant reaches them.
///
/// A bounded grant sees a user who is a member of at least one org it reaches, and of
/// them only what those orgs own: memberships, workspace memberships, invitations and
/// the partners they operate. Anyone else is the 404 a missing user gets (`user_scope`).
pub async fn get_user_detail(
    AuthenticatedUserExtractor(actor): AuthenticatedUserExtractor,
    Path(user_id): Path<Uuid>,
) -> Result<Json<AdminUserDetail>, StatusCode> {
    let db = establish_connection().await.map_err(internal)?;
    let user = users::Entity::find_by_id(user_id)
        .one(&db)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let reach =
        user_scope::deny_user_out_of_scope(&db, &actor, user.id, user_scope::reaches_one_of)
            .await?;
    let detail = load_user_detail(&db, user, reach.as_deref())
        .await
        .map_err(internal)?;
    Ok(Json(detail))
}

/// The detail pane for `user`, its org-owned rows narrowed to `reach` (`None` = all).
pub(super) async fn load_user_detail(
    db: &sea_orm::DatabaseConnection,
    user: users::Model,
    reach: Option<&[Uuid]>,
) -> Result<AdminUserDetail, sea_orm::DbErr> {
    // `user.email`, never a display label: platform standing is keyed by address, and a
    // label falls back to the (non-unique) `name`, which would let a user be reported
    // as staff by being named after one.
    let address = user.email.as_deref().unwrap_or_default();
    // An ended grant holds no standing, so it is not reported as staff here either.
    let grant = app_admins::Entity::find()
        .filter(app_admins::Column::Email.eq(address.to_ascii_lowercase()))
        .one(db)
        .await?;
    let is_app_admin = match grant {
        Some(row) => !grant_expiry::is_expired(
            grant_expiry::expiry_of(db, row.id).await?,
            chrono::Utc::now(),
        ),
        None => false,
    };
    let org_memberships = load_user_org_memberships(db, user.id, reach).await?;
    let workspace_memberships = load_user_workspace_memberships(db, user.id, reach).await?;
    let invitations = load_user_invitations(db, address, reach).await?;
    let partners = lookup_partner_admins_in(db, &[user.id], reach)
        .await?
        .remove(&user.id)
        .unwrap_or_default();

    Ok(AdminUserDetail {
        id: user.id,
        email: user.label().to_string(),
        name: user.name,
        status: user.status.as_str().to_string(),
        created_at: user.created_at.to_rfc3339(),
        last_login_at: user.last_login_at.to_rfc3339(),
        picture: user.picture,
        email_verified: user.email_verified,
        is_app_admin,
        org_memberships,
        workspace_memberships,
        invitations,
        partners,
    })
}

/// `GET /admin/users/{id}/org-memberships` — narrowed exactly as [`get_user_detail`].
pub async fn list_org_memberships(
    AuthenticatedUserExtractor(actor): AuthenticatedUserExtractor,
    Path(user_id): Path<Uuid>,
) -> Result<Json<Vec<UserOrgMembership>>, StatusCode> {
    let db = establish_connection().await.map_err(internal)?;
    let reach =
        user_scope::deny_user_out_of_scope(&db, &actor, user_id, user_scope::reaches_one_of)
            .await?;
    let memberships = load_user_org_memberships(&db, user_id, reach.as_deref())
        .await
        .map_err(internal)?;
    Ok(Json(memberships))
}

/// Outstanding (`pending`) invitations for `email`, expired ones included.
///
/// Expired rows are the point of this list, not noise to filter: they are
/// invisible to the tenant's own settings screen until it fetches them too,
/// and they're what blocks a re-invite.
pub(super) async fn load_user_invitations(
    db: &sea_orm::DatabaseConnection,
    email: &str,
    reach: Option<&[Uuid]>,
) -> Result<Vec<UserInvitation>, sea_orm::DbErr> {
    let now = Utc::now().fixed_offset();
    let mut query = org_invitations::Entity::find()
        .filter(org_invitations::Column::Email.eq(email.to_ascii_lowercase()))
        .filter(org_invitations::Column::Status.eq(InviteStatus::Pending));
    if let Some(orgs) = reach {
        query = query.filter(org_invitations::Column::OrgId.is_in(orgs.to_vec()));
    }
    let invitations = query
        .order_by_desc(org_invitations::Column::CreatedAt)
        .all(db)
        .await?;
    if invitations.is_empty() {
        return Ok(Vec::new());
    }

    let org_ids: Vec<Uuid> = invitations.iter().map(|i| i.org_id).collect();
    let orgs = organizations::Entity::find()
        .filter(organizations::Column::Id.is_in(org_ids))
        .all(db)
        .await?;
    let org_map: HashMap<Uuid, organizations::Model> =
        orgs.into_iter().map(|o| (o.id, o)).collect();

    Ok(invitations
        .into_iter()
        .map(|inv| {
            let org = org_map.get(&inv.org_id);
            UserInvitation {
                id: inv.id,
                org_id: inv.org_id,
                org_slug: org.map(|o| o.slug.clone()).unwrap_or_default(),
                org_name: org.map(|o| o.name.clone()).unwrap_or_default(),
                role: inv.role.as_str().to_string(),
                created_at: inv.created_at.to_rfc3339(),
                expires_at: inv.expires_at.to_rfc3339(),
                is_expired: inv.is_expired(now),
            }
        })
        .collect())
}

pub(super) async fn lookup_org_slug<C>(db: &C, org_id: Uuid) -> Option<String>
where
    C: sea_orm::ConnectionTrait,
{
    organizations::Entity::find_by_id(org_id)
        .one(db)
        .await
        .ok()
        .flatten()
        .map(|o| o.slug)
}

pub(super) async fn load_user_org_memberships(
    db: &sea_orm::DatabaseConnection,
    user_id: Uuid,
    reach: Option<&[Uuid]>,
) -> Result<Vec<UserOrgMembership>, sea_orm::DbErr> {
    let mut query = org_members::Entity::find().filter(org_members::Column::UserId.eq(user_id));
    if let Some(orgs) = reach {
        query = query.filter(org_members::Column::OrgId.is_in(orgs.to_vec()));
    }
    let rows = query
        .order_by_asc(org_members::Column::CreatedAt)
        .all(db)
        .await?;

    // Batch the org lookups into a single query instead of one per row.
    let org_ids: Vec<Uuid> = rows.iter().map(|m| m.org_id).collect();
    let orgs_by_id: HashMap<Uuid, organizations::Model> = organizations::Entity::find()
        .filter(organizations::Column::Id.is_in(org_ids))
        .all(db)
        .await?
        .into_iter()
        .map(|o| (o.id, o))
        .collect();

    let mut out = Vec::with_capacity(rows.len());
    for m in rows {
        if let Some(org) = orgs_by_id.get(&m.org_id) {
            out.push(UserOrgMembership {
                org_id: org.id,
                org_slug: org.slug.clone(),
                org_name: org.name.clone(),
                role: m.role.as_str().to_string(),
                joined_at: m.created_at.to_rfc3339(),
            });
        }
    }
    Ok(out)
}

pub(super) async fn load_user_workspace_memberships(
    db: &sea_orm::DatabaseConnection,
    user_id: Uuid,
    reach: Option<&[Uuid]>,
) -> Result<Vec<UserWorkspaceMembership>, sea_orm::DbErr> {
    let rows = workspace_members::Entity::find()
        .filter(workspace_members::Column::UserId.eq(user_id))
        .order_by_asc(workspace_members::Column::CreatedAt)
        .all(db)
        .await?;

    // Batch the workspace lookups into a single query instead of one per row.
    let workspace_ids: Vec<Uuid> = rows.iter().map(|m| m.workspace_id).collect();
    let workspaces_by_id: HashMap<Uuid, entity::workspaces::Model> =
        entity::workspaces::Entity::find()
            .filter(entity::workspaces::Column::Id.is_in(workspace_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|ws| (ws.id, ws))
            .collect();

    let mut out = Vec::with_capacity(rows.len());
    for m in rows {
        // A workspace is its org's row; an org-less one is platform-level.
        if let Some(ws) = workspaces_by_id
            .get(&m.workspace_id)
            .filter(|ws| user_scope::row_in_scope(reach, ws.org_id))
        {
            out.push(UserWorkspaceMembership {
                workspace_id: ws.id,
                workspace_name: ws.name.clone(),
                role: m.role.as_str().to_string(),
                joined_at: m.created_at.to_rfc3339(),
            });
        }
    }
    Ok(out)
}
