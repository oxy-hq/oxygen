//! The per-page reads of `GET /admin/users` (`list_users`): one `IN (..)` query per
//! summary column, whatever the page size, plus the list's one filter and its total.
//!
//! Out of `users_admin.rs` so the directory's paging (total count, `?filter=no-org`,
//! 2026-12-02) did not grow that file further.

use std::collections::HashMap;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use entity::users::UserStatus;
use entity::{org_members, users};
use oxy_app_core::pagination::Paged;
use oxy_server_authz::staff::scope;
use sea_orm::{
    ColumnTrait, DatabaseBackend, EntityTrait, FromQueryResult, QueryFilter, Select, Statement,
};
use uuid::Uuid;

use super::{
    AdminUserRow, NO_ORG_FILTER, PlatformGrantRef, TOTAL_COUNT_HEADER, UserPartnerRef,
    sql_placeholders,
};

/// `?filter=`: `no-org` keeps the active people who belong to no org (service accounts
/// are in none by design, so they are left out). Absent or blank filters nothing; any
/// other value is a 400, so a typo cannot quietly list everyone.
pub(super) fn narrow_by_filter(
    query: Select<users::Entity>,
    filter: Option<&str>,
) -> Result<Select<users::Entity>, StatusCode> {
    match filter.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(query),
        Some(NO_ORG_FILTER) => Ok(query
            .filter(users::Column::Status.eq(UserStatus::Active))
            .filter(
                users::Column::Id.not_in_subquery(
                    sea_orm::sea_query::Query::select()
                        .column(org_members::Column::UserId)
                        .from(org_members::Entity)
                        .to_owned(),
                ),
            )
            .filter(
                users::Column::Id.not_in_subquery(
                    sea_orm::sea_query::Query::select()
                        .column(entity::service_accounts::Column::UserId)
                        .from(entity::service_accounts::Entity)
                        .to_owned(),
                ),
            )),
        Some(_) => Err(StatusCode::BAD_REQUEST),
    }
}

/// What a page of rows says about each user's orgs, read for the whole page at once:
/// membership counts, partners administered and top role (only the orgs in `reach`), and
/// which rows are service accounts.
pub(super) struct PageSummaries {
    org_counts: HashMap<Uuid, i64>,
    partner_map: HashMap<Uuid, Vec<UserPartnerRef>>,
    role_map: HashMap<Uuid, String>,
    service_accounts: std::collections::HashSet<Uuid>,
}

impl PageSummaries {
    pub(super) async fn load(
        db: &sea_orm::DatabaseConnection,
        user_ids: &[Uuid],
        reach: Option<&[Uuid]>,
    ) -> Result<Self, sea_orm::DbErr> {
        Ok(Self {
            org_counts: count_user_org_memberships_in(db, user_ids, reach).await?,
            partner_map: lookup_partner_admins_in(db, user_ids, reach).await?,
            role_map: lookup_top_org_role_in(db, user_ids, reach).await?,
            service_accounts: service_accounts_in(db, user_ids).await?,
        })
    }

    /// One directory row: the user, their platform grant (by address), and this page's
    /// org summaries.
    pub(super) fn row(&self, u: users::Model, grant: Option<&PlatformGrantRef>) -> AdminUserRow {
        AdminUserRow {
            id: u.id,
            email: u.label().to_string(),
            name: u.name.clone(),
            status: u.status.as_str().to_string(),
            created_at: u.created_at.to_rfc3339(),
            last_login_at: u.last_login_at.to_rfc3339(),
            is_app_admin: grant.is_some(),
            platform_role: grant.map(|g| g.role.clone()),
            platform_scope_all: grant.is_none_or(|g| g.scope_all),
            platform_scope_org_count: grant.map(|g| g.scope_org_count).unwrap_or(0),
            org_count: self.org_counts.get(&u.id).copied().unwrap_or(0),
            is_service_account: self.service_accounts.contains(&u.id),
            partners: self.partner_map.get(&u.id).cloned().unwrap_or_default(),
            top_org_role: self.role_map.get(&u.id).cloned(),
        }
    }
}

/// The page as `Paged` serializes it (a bare array, `Link`), plus [`TOTAL_COUNT_HEADER`].
pub(super) fn with_total(paged: Paged<AdminUserRow>, total: u64) -> Response {
    let mut response = paged.into_response();
    response.headers_mut().insert(
        axum::http::HeaderName::from_static(TOTAL_COUNT_HEADER),
        axum::http::HeaderValue::from(total),
    );
    response
}

/// Which of these users are service accounts. One `IN (...)` read per page.
pub(super) async fn service_accounts_in(
    db: &sea_orm::DatabaseConnection,
    user_ids: &[Uuid],
) -> Result<std::collections::HashSet<Uuid>, sea_orm::DbErr> {
    if user_ids.is_empty() {
        return Ok(Default::default());
    }
    let rows = entity::prelude::ServiceAccounts::find()
        .filter(entity::service_accounts::Column::UserId.is_in(user_ids.to_vec()))
        .all(db)
        .await?;
    Ok(rows.into_iter().map(|a| a.user_id).collect())
}

#[derive(FromQueryResult)]
struct UserIdCountRow {
    user_id: Uuid,
    cnt: i64,
}

/// Memberships per user, counting only the orgs in `reach` (`None` = all).
async fn count_user_org_memberships_in(
    db: &sea_orm::DatabaseConnection,
    user_ids: &[Uuid],
    reach: Option<&[Uuid]>,
) -> Result<HashMap<Uuid, i64>, sea_orm::DbErr> {
    if user_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = sql_placeholders(user_ids.len());
    let mut values: Vec<sea_orm::Value> = user_ids.iter().map(|id| (*id).into()).collect();
    let scoped = scope::org_scope_clause("org_id", reach, &mut values);
    let sql = format!(
        "SELECT user_id, COUNT(*)::bigint AS cnt FROM org_members \
         WHERE user_id IN ({placeholders}){scoped} GROUP BY user_id"
    );
    let rows = UserIdCountRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(db)
    .await?;
    Ok(rows.into_iter().map(|r| (r.user_id, r.cnt)).collect())
}

#[derive(FromQueryResult)]
struct PartnerAdminRow {
    user_id: Uuid,
    partner_id: Uuid,
    partner_name: String,
}

/// Which partners each user holds a role at, and which role.
///
/// Keyed on `user_id`, not email: the old `partner_members` table keyed grants by
/// email so they could precede first sign-in, and left `user_id` NULL forever.
/// That duplicate membership system is gone — a partner's people are members of
/// the partner org, and org invitations already cover the not-yet-signed-up case.
///
/// The chain is: the user is an `org_members` row in an org that holds a
/// `partner_grant`, AND that membership carries a `partner_role_binding`. A member
/// of Acme with no binding is just an Acme employee, so they correctly get nothing.
///
/// A partner is an org, so `reach` narrows it like any org-owned row (`None` = all).
pub(super) async fn lookup_partner_admins_in(
    db: &sea_orm::DatabaseConnection,
    user_ids: &[Uuid],
    reach: Option<&[Uuid]>,
) -> Result<HashMap<Uuid, Vec<UserPartnerRef>>, sea_orm::DbErr> {
    if user_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = sql_placeholders(user_ids.len());
    let mut values: Vec<sea_orm::Value> = user_ids.iter().map(|id| (*id).into()).collect();
    let scoped = scope::org_scope_clause("om.org_id", reach, &mut values);
    let sql = format!(
        "SELECT om.user_id, o.id AS partner_id, o.name AS partner_name \
         FROM org_members om \
         JOIN partner_role_bindings prb ON prb.org_member_id = om.id \
         JOIN partner_grants pg ON pg.org_id = om.org_id \
         JOIN organizations o ON o.id = om.org_id \
         WHERE om.user_id IN ({placeholders}) AND pg.status = 'active'{scoped}"
    );
    let rows = PartnerAdminRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(db)
    .await?;

    let mut out: HashMap<Uuid, Vec<UserPartnerRef>> = HashMap::new();
    for r in rows {
        out.entry(r.user_id).or_default().push(UserPartnerRef {
            id: r.partner_id,
            name: r.partner_name,
        });
    }
    Ok(out)
}

#[derive(FromQueryResult)]
struct TopRoleRow {
    user_id: Uuid,
    role: String,
}

/// Each user's HIGHEST org role (owner > admin > member) — the tenant hierarchy
/// the directory was missing. Ordered in SQL so one query answers it for a page.
/// Only the orgs in `reach` count (`None` = all).
async fn lookup_top_org_role_in(
    db: &sea_orm::DatabaseConnection,
    user_ids: &[Uuid],
    reach: Option<&[Uuid]>,
) -> Result<HashMap<Uuid, String>, sea_orm::DbErr> {
    if user_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = sql_placeholders(user_ids.len());
    let mut values: Vec<sea_orm::Value> = user_ids.iter().map(|id| (*id).into()).collect();
    let scoped = scope::org_scope_clause("org_id", reach, &mut values);
    let sql = format!(
        "SELECT DISTINCT ON (user_id) user_id, role FROM org_members \
         WHERE user_id IN ({placeholders}){scoped} \
         ORDER BY user_id, CASE role \
           WHEN 'owner' THEN 0 WHEN 'admin' THEN 1 ELSE 2 END"
    );
    let rows = TopRoleRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(db)
    .await?;
    Ok(rows.into_iter().map(|r| (r.user_id, r.role)).collect())
}
