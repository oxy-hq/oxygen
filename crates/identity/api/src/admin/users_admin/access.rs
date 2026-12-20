//! `GET /admin/users/{id}/access` — one person's access across every tier, on one
//! page: their staff grant, the partners they operate, each org with its workspaces,
//! teams, positions and apps, frontline enrolment, tokens and live assume sessions.
//!
//! The same gate and the same fence as the detail route: a grant bounded to some orgs
//! sees a person who is a member of one of them, and of that person only what those
//! orgs own. Every read is batched per person, never one per app or workspace.
//!
//! It reports what the rows say. Whether a decision is allowed is the model's
//! (`POST /admin/access/explain`); this is the inventory beside it.

use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use chrono::Utc;
use entity::{
    admin_assume_sessions, api_tokens, app_admins, org_frontline_members, partner_capabilities,
    partner_orgs, users,
};
use oxy_access::globals::is_global_owner;
use oxy_access::staff::grant_expiry;
use oxy_access::{Caller, staff::grant_expiry::is_expired};
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_authz::{Cap, PlatformRole};
use oxy_platform::db::establish_connection;
use sea_orm::{ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, QueryOrder};
use uuid::Uuid;

use super::access_apps::AppReads;
use super::access_dto::{
    AccessUser, AssumeAccess, FrontlineAccess, NamedOrg, PartnerAccess, PlatformAccess,
    TokenAccess, UserAccess,
};
use super::access_orgs::{load_orgs, read_org_names};
use super::page_lookups::lookup_partner_admins_in;
use super::support::internal;
use crate::admin::user_scope;

/// `GET /admin/users/{id}/access` — narrowed exactly as the detail route.
pub async fn get_user_access(
    AuthenticatedUserExtractor(actor): AuthenticatedUserExtractor,
    Path(user_id): Path<Uuid>,
) -> Result<Json<UserAccess>, StatusCode> {
    let db = establish_connection().await.map_err(internal)?;
    let user = users::Entity::find_by_id(user_id)
        .one(&db)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let reach =
        user_scope::deny_user_out_of_scope(&db, &actor, user.id, user_scope::reaches_one_of)
            .await?;
    let access = load_user_access(&db, user, reach.as_deref())
        .await
        .map_err(internal)?;
    Ok(Json(access))
}

async fn load_user_access(
    db: &DatabaseConnection,
    user: users::Model,
    reach: Option<&[Uuid]>,
) -> Result<UserAccess, DbErr> {
    let is_owner = is_global_owner(&Caller::from_user(&oxy_authn::authenticated_user_from_row(
        user.clone(),
    )));
    let platform = load_platform(db, user.email.as_deref(), reach).await?;
    let partners = load_partners(db, user.id, reach).await?;
    let frontline_rows = frontline_rows(db, user.id, reach).await?;
    let frontline_orgs: Vec<Uuid> = frontline_rows.iter().map(|m| m.org_id).collect();
    let (orgs, apps) = load_orgs(db, user.id, reach, &frontline_orgs).await?;
    let frontline = lay_out_frontline(db, &frontline_rows, &apps).await?;
    Ok(UserAccess {
        tokens: load_tokens(db, user.id).await?,
        assume: load_assume(db, user.id, reach).await?,
        user: AccessUser {
            id: user.id,
            email: user.label().to_string(),
            name: user.name,
            status: user.status.as_str().to_string(),
            last_login_at: user.last_login_at.to_rfc3339(),
        },
        is_global_owner: is_owner,
        platform,
        partners,
        orgs,
        frontline,
    })
}

/// The stored grant, ended or not. An unnameable role still shows (by its stored id,
/// with no capabilities): this reports the row, and the loader is what drops it.
async fn load_platform(
    db: &DatabaseConnection,
    email: Option<&str>,
    reach: Option<&[Uuid]>,
) -> Result<Option<PlatformAccess>, DbErr> {
    let Some(email) = email.map(str::to_ascii_lowercase) else {
        return Ok(None);
    };
    let Some(row) = app_admins::Entity::find()
        .filter(app_admins::Column::Email.eq(email))
        .one(db)
        .await?
    else {
        return Ok(None);
    };
    let expires_at = grant_expiry::expiry_of(db, row.id).await?;
    let role = PlatformRole::from_str(&row.role);
    let scope_orgs = if row.scope_all {
        Vec::new()
    } else {
        grant_scope_orgs(db, row.id, reach).await?
    };
    Ok(Some(PlatformAccess {
        role_label: role.map_or_else(|| row.role.clone(), |r| r.label().to_string()),
        capabilities: role.map_or_else(Vec::new, |r| {
            r.caps().into_iter().map(Cap::as_str).collect()
        }),
        role: row.role,
        scope_all: row.scope_all,
        scope_orgs,
        expires_at: expires_at.map(|at| at.to_rfc3339()),
        expired: is_expired(expires_at, Utc::now()),
    }))
}

async fn grant_scope_orgs(
    db: &DatabaseConnection,
    grant_id: Uuid,
    reach: Option<&[Uuid]>,
) -> Result<Vec<NamedOrg>, DbErr> {
    let mut ids: Vec<Uuid> = entity::app_admin_scope_orgs::Entity::find()
        .filter(entity::app_admin_scope_orgs::Column::AppAdminId.eq(grant_id))
        .all(db)
        .await?
        .into_iter()
        .map(|s| s.org_id)
        .filter(|id| reach.is_none_or(|orgs| orgs.contains(id)))
        .collect();
    ids.sort();
    let names = read_org_names(db, &ids).await?;
    Ok(ids
        .into_iter()
        .filter_map(|id| {
            Some(NamedOrg {
                name: names.get(&id)?.clone(),
                id,
            })
        })
        .collect())
}

/// The ids of the capabilities a partner holds, from its `partner_capabilities` row.
fn partner_caps(row: &partner_capabilities::Model) -> Vec<&'static str> {
    [
        (row.manage_members, Cap::ManageMembers),
        (row.manage_apps, Cap::ManageApps),
        (row.develop_apps, Cap::DevelopApps),
        (row.view_audit, Cap::ViewAudit),
        (row.manage_billing, Cap::ManageBilling),
        (row.manage_secrets, Cap::ManageSecrets),
        (row.create_orgs, Cap::CreateOrgs),
        (row.manage_org_settings, Cap::ManageOrgSettings),
    ]
    .into_iter()
    .filter_map(|(held, cap)| held.then(|| cap.as_str()))
    .collect()
}

async fn load_partners(
    db: &DatabaseConnection,
    user_id: Uuid,
    reach: Option<&[Uuid]>,
) -> Result<Vec<PartnerAccess>, DbErr> {
    let operated = lookup_partner_admins_in(db, &[user_id], reach)
        .await?
        .remove(&user_id)
        .unwrap_or_default();
    if operated.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = operated.iter().map(|p| p.id).collect();
    let caps = partner_capabilities::Entity::find()
        .filter(partner_capabilities::Column::OrgId.is_in(ids.clone()))
        .all(db)
        .await?;
    let clients = partner_orgs::Entity::find()
        .filter(partner_orgs::Column::PartnerOrgId.is_in(ids))
        .all(db)
        .await?;
    Ok(operated
        .into_iter()
        .map(|partner| PartnerAccess {
            capabilities: caps
                .iter()
                .find(|c| c.org_id == partner.id)
                .map_or_else(Vec::new, partner_caps),
            client_orgs: clients
                .iter()
                .filter(|c| c.partner_org_id == partner.id)
                .filter(|c| reach.is_none_or(|orgs| orgs.contains(&c.managed_org_id)))
                .count(),
            partner_id: partner.id,
            partner_name: partner.name,
        })
        .collect())
}

async fn frontline_rows(
    db: &DatabaseConnection,
    user_id: Uuid,
    reach: Option<&[Uuid]>,
) -> Result<Vec<org_frontline_members::Model>, DbErr> {
    let mut query = org_frontline_members::Entity::find()
        .filter(org_frontline_members::Column::UserId.eq(user_id));
    if let Some(orgs) = reach {
        query = query.filter(org_frontline_members::Column::OrgId.is_in(orgs.to_vec()));
    }
    query.all(db).await
}

async fn lay_out_frontline(
    db: &DatabaseConnection,
    rows: &[org_frontline_members::Model],
    apps: &AppReads,
) -> Result<Vec<FrontlineAccess>, DbErr> {
    let ids: Vec<Uuid> = rows.iter().map(|r| r.org_id).collect();
    let names = read_org_names(db, &ids).await?;
    let mut out: Vec<FrontlineAccess> = rows
        .iter()
        .filter_map(|r| {
            Some(FrontlineAccess {
                org_id: r.org_id,
                org_name: names.get(&r.org_id)?.clone(),
                status: r.status.clone(),
                apps: apps.frontline_in(r.org_id),
            })
        })
        .collect();
    out.sort_by(|a, b| a.org_name.cmp(&b.org_name));
    Ok(out)
}

async fn load_tokens(db: &DatabaseConnection, user_id: Uuid) -> Result<TokenAccess, DbErr> {
    let rows = api_tokens::Entity::find()
        .filter(api_tokens::Column::PrincipalUserId.eq(user_id))
        .all(db)
        .await?;
    let now = Utc::now();
    let live: Vec<_> = rows
        .iter()
        .filter(|t| t.revoked_at.is_none() && t.expires_at.is_none_or(|at| at.to_utc() > now))
        .collect();
    Ok(TokenAccess {
        total: rows.len() as u64,
        live: live.len() as u64,
        platform: live.iter().filter(|t| t.platform).count() as u64,
        partner: live.iter().filter(|t| t.partner).count() as u64,
        last_used_at: rows
            .iter()
            .filter_map(|t| t.last_used_at)
            .max()
            .map(|at| at.to_rfc3339()),
    })
}

async fn load_assume(
    db: &DatabaseConnection,
    user_id: Uuid,
    reach: Option<&[Uuid]>,
) -> Result<Vec<AssumeAccess>, DbErr> {
    let mut query = admin_assume_sessions::Entity::find()
        .filter(admin_assume_sessions::Column::ActorUserId.eq(user_id))
        .filter(admin_assume_sessions::Column::EndedAt.is_null())
        .filter(admin_assume_sessions::Column::ExpiresAt.gt(Utc::now().fixed_offset()));
    if let Some(orgs) = reach {
        query = query.filter(admin_assume_sessions::Column::OrgId.is_in(orgs.to_vec()));
    }
    let sessions = query
        .order_by_desc(admin_assume_sessions::Column::StartedAt)
        .all(db)
        .await?;
    let ids: Vec<Uuid> = sessions.iter().map(|s| s.org_id).collect();
    let names = read_org_names(db, &ids).await?;
    Ok(sessions
        .into_iter()
        .filter_map(|s| {
            Some(AssumeAccess {
                org_name: names.get(&s.org_id)?.clone(),
                org_id: s.org_id,
                started_at: s.started_at.to_rfc3339(),
                expires_at: s.expires_at.to_rfc3339(),
            })
        })
        .collect())
}
