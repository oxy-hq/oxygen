//! `GET /admin/orgs-meta`: the org directory and the batched lookups behind it.

use std::collections::{HashMap, HashSet};

use super::dto::{AdminOrgMeta, ListMetaQuery, OrgPartnerRef};
use super::support::internal;
use axum::extract::{OriginalUri, Query};
use axum::http::StatusCode;
use entity::org_members::OrgRole;
use entity::{org_members, users};
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_platform::db::establish_connection;
use oxy_surface_core::pagination::{self, Paged, trim_overfetch};
use sea_orm::{
    ColumnTrait, DatabaseBackend, EntityTrait, FromQueryResult, QueryFilter, QueryOrder,
    QuerySelect, Statement,
};
use uuid::Uuid;

use oxy_access::staff::admin_scope::AdminScope;

/// Every org that holds a partner grant. Small (a handful of partners), so one
/// unfiltered read is cheaper than a join per page.
pub(super) async fn partner_grant_ids(
    db: &sea_orm::DatabaseConnection,
) -> Result<std::collections::HashSet<Uuid>, StatusCode> {
    Ok(entity::prelude::PartnerGrants::find()
        .all(db)
        .await
        .map_err(|e| {
            tracing::error!("orgs_admin: load partner grants: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .into_iter()
        .map(|g| g.org_id)
        .collect())
}

/// `GET /admin/orgs-meta` — the tenant directory.
///
/// **Narrowed by the caller's grant scope, in the query.** Every detail and write on
/// this router already answers 404 for an org outside the grant, on the reasoning that
/// a bounded operator must not learn an org exists by probing it — and this listing
/// handed the same caller every org's name, slug, owner address and member count. A
/// bounded grant now lists the orgs it names; the filter sits ahead of the paging, so
/// pages are full and `rel="next"` is exact.
pub async fn list_orgs_meta(
    AuthenticatedUserExtractor(_): AuthenticatedUserExtractor,
    scope: AdminScope,
    OriginalUri(uri): OriginalUri,
    Query(q): Query<ListMetaQuery>,
) -> Result<Paged<AdminOrgMeta>, StatusCode> {
    let db = establish_connection().await.map_err(internal)?;
    let reach = scope.org_vec();
    let page = q.page.unwrap_or(0);
    // CLAMPED AT BOTH ENDS. `?page_size=0` past a top-only clamp is an infinite
    // pagination loop, not an empty page: the offset stays 0 on every page while
    // `page + 1` keeps advancing, so every request answers `[]` with a link to
    // the next one. See `oxy_surface_core::pagination`.
    let page_size = q.page_size.unwrap_or(50).clamp(1, 200);

    let query = crate::admin::directories::org_directory(&q, reach)?;

    // `page_size + 1`: the extra row is how the `Link: rel="next"` below knows a
    // next page exists, with no COUNT(*) that could disagree with this query.
    let mut orgs = query
        .offset(page.saturating_mul(page_size))
        .limit(page_size + 1)
        .all(&db)
        .await
        .map_err(internal)?;
    let has_more = trim_overfetch(&mut orgs, page_size);

    let out = org_metas(&db, orgs).await?;

    // 0-indexed `page`, which is the reason the next page is handed over as a
    // URL: `admin/explorer.rs` counts from 1 under the same parameter name.
    Ok(pagination::page(
        out,
        has_more,
        &uri,
        // Saturating so `?page=<u64::MAX>` cannot panic a debug build; the
        // offset below saturates for the same reason.
        &[("page", page.saturating_add(1).to_string())],
    ))
}

/// The per-row lookups of one directory page.
struct OrgLookups {
    member_counts: HashMap<Uuid, i64>,
    workspace_counts: HashMap<Uuid, i64>,
    owner_emails: HashMap<Uuid, String>,
    partners: HashMap<Uuid, OrgPartnerRef>,
}

impl OrgLookups {
    /// Pre-aggregate the per-row lookups into IN (...) GROUP BY queries indexed
    /// into HashMaps. Four extra queries per list is O(1) per page instead of
    /// O(4N) — the previous loop was a real N+1.
    async fn load(db: &sea_orm::DatabaseConnection, org_ids: &[Uuid]) -> Result<Self, StatusCode> {
        Ok(Self {
            member_counts: count_org_members_in(db, org_ids).await.map_err(internal)?,
            workspace_counts: count_org_workspaces_in(db, org_ids)
                .await
                .map_err(internal)?,
            owner_emails: lookup_owner_emails_in(db, org_ids)
                .await
                .map_err(internal)?,
            partners: lookup_partners_for_orgs(db, org_ids)
                .await
                .map_err(internal)?,
        })
    }

    fn meta(
        &self,
        org: entity::organizations::Model,
        partner_org_ids: &HashSet<Uuid>,
    ) -> AdminOrgMeta {
        AdminOrgMeta {
            member_count: self.member_counts.get(&org.id).copied().unwrap_or(0),
            workspace_count: self.workspace_counts.get(&org.id).copied().unwrap_or(0),
            owner_email: self.owner_emails.get(&org.id).cloned(),
            partner: self.partners.get(&org.id).cloned(),
            is_partner: partner_org_ids.contains(&org.id),
            id: org.id,
            name: org.name,
            slug: org.slug,
            created_at: org.created_at.to_rfc3339(),
        }
    }
}

/// The directory rows for one page of orgs, with their counts, owner and partner.
async fn org_metas(
    db: &sea_orm::DatabaseConnection,
    orgs: Vec<entity::organizations::Model>,
) -> Result<Vec<AdminOrgMeta>, StatusCode> {
    let org_ids: Vec<Uuid> = orgs.iter().map(|o| o.id).collect();
    let lookups = OrgLookups::load(db, &org_ids).await?;
    let partner_org_ids = partner_grant_ids(db).await?;
    Ok(orgs
        .into_iter()
        .map(|org| lookups.meta(org, &partner_org_ids))
        .collect())
}

pub(super) async fn lookup_owner_email(
    db: &sea_orm::DatabaseConnection,
    org_id: Uuid,
) -> Option<String> {
    let owner = org_members::Entity::find()
        .filter(org_members::Column::OrgId.eq(org_id))
        .filter(org_members::Column::Role.eq(OrgRole::Owner))
        .order_by_asc(org_members::Column::CreatedAt)
        .one(db)
        .await
        .ok()
        .flatten()?;
    users::Entity::find_by_id(owner.user_id)
        .one(db)
        .await
        .ok()
        .flatten()
        // `and_then`, not `map`: the owner's address is itself optional now, so
        // "no owner row" and "owner has no mailbox" both collapse to None —
        // which is what every caller of this already handles.
        .and_then(|u| u.email)
}

#[derive(FromQueryResult)]
pub(super) struct OrgIdCountRow {
    org_id: Uuid,
    cnt: i64,
}

#[derive(FromQueryResult)]
pub(super) struct OrgIdEmailRow {
    org_id: Uuid,
    email: String,
}

#[derive(FromQueryResult)]
pub(super) struct OrgPartnerRow {
    org_id: Uuid,
    partner_id: Uuid,
    partner_name: String,
    partner_slug: String,
}

/// IN (...) join `partner_orgs` → `organizations`: the managing partner per org.
///
/// A partner IS an org, so the partner's name/slug come from `organizations` —
/// there is no `partners` table any more. `partner_orgs.managed_org_id` is
/// UNIQUE (one partner per client), so at most one row per org. Empty `org_ids`
/// returns an empty map without round-tripping the DB.
pub(super) async fn lookup_partners_for_orgs(
    db: &sea_orm::DatabaseConnection,
    org_ids: &[Uuid],
) -> Result<HashMap<Uuid, OrgPartnerRef>, sea_orm::DbErr> {
    if org_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = sql_placeholders(org_ids.len());
    let sql = format!(
        "SELECT po.managed_org_id AS org_id, o.id AS partner_id, o.name AS partner_name, \
                o.slug AS partner_slug \
         FROM partner_orgs po JOIN organizations o ON o.id = po.partner_org_id \
         WHERE po.managed_org_id IN ({placeholders})"
    );
    let values: Vec<sea_orm::Value> = org_ids.iter().map(|id| (*id).into()).collect();
    let rows = OrgPartnerRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            (
                r.org_id,
                OrgPartnerRef {
                    id: r.partner_id,
                    name: r.partner_name,
                    slug: r.partner_slug,
                },
            )
        })
        .collect())
}

/// IN (...) + GROUP BY member_count per org. Empty `org_ids` returns an
/// empty map without round-tripping the DB.
pub(super) async fn count_org_members_in(
    db: &sea_orm::DatabaseConnection,
    org_ids: &[Uuid],
) -> Result<HashMap<Uuid, i64>, sea_orm::DbErr> {
    if org_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = sql_placeholders(org_ids.len());
    let sql = format!(
        "SELECT org_id, COUNT(*)::bigint AS cnt FROM org_members \
         WHERE org_id IN ({placeholders}) GROUP BY org_id"
    );
    let values: Vec<sea_orm::Value> = org_ids.iter().map(|id| (*id).into()).collect();
    let rows = OrgIdCountRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(db)
    .await?;
    Ok(rows.into_iter().map(|r| (r.org_id, r.cnt)).collect())
}

/// IN (...) + GROUP BY workspace_count per org.
pub(super) async fn count_org_workspaces_in(
    db: &sea_orm::DatabaseConnection,
    org_ids: &[Uuid],
) -> Result<HashMap<Uuid, i64>, sea_orm::DbErr> {
    if org_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = sql_placeholders(org_ids.len());
    let sql = format!(
        "SELECT org_id, COUNT(*)::bigint AS cnt FROM workspaces \
         WHERE org_id IN ({placeholders}) GROUP BY org_id"
    );
    let values: Vec<sea_orm::Value> = org_ids.iter().map(|id| (*id).into()).collect();
    let rows = OrgIdCountRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(db)
    .await?;
    Ok(rows.into_iter().map(|r| (r.org_id, r.cnt)).collect())
}

/// One join against (org_members, users) returning the earliest-joined
/// Owner email per org. Equivalent to looping `lookup_owner_email` but
/// without the per-org round-trips.
pub(super) async fn lookup_owner_emails_in(
    db: &sea_orm::DatabaseConnection,
    org_ids: &[Uuid],
) -> Result<HashMap<Uuid, String>, sea_orm::DbErr> {
    if org_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = sql_placeholders(org_ids.len());
    // DISTINCT ON picks the earliest-created Owner row per org, matching the
    // single-row variant that orders by created_at ASC LIMIT 1.
    let sql = format!(
        "SELECT DISTINCT ON (m.org_id) m.org_id AS org_id, u.email AS email \
         FROM org_members m JOIN users u ON u.id = m.user_id \
         WHERE m.org_id IN ({placeholders}) AND m.role = 'owner' \
         ORDER BY m.org_id, m.created_at ASC"
    );
    let values: Vec<sea_orm::Value> = org_ids.iter().map(|id| (*id).into()).collect();
    let rows = OrgIdEmailRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(db)
    .await?;
    Ok(rows.into_iter().map(|r| (r.org_id, r.email)).collect())
}

/// Build a `$1, $2, ..., $n` placeholder string for use inside an IN clause.
pub(super) fn sql_placeholders(n: usize) -> String {
    (1..=n)
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(", ")
}
