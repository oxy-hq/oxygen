//! The user directory's query, free of HTTP: filters, paging, and the per-page lookups.
//!
//! `GET /admin/users` ([`super::list::list_users`]) resolves the caller's reach, calls
//! [`list_directory`] and serializes the page. The directory is **narrowed by the
//! caller's grant, in the query**, ahead of the paging: a bounded grant lists the members
//! of the orgs it reaches, so pages are full and `rel="next"` is exact, and each row's
//! org-owned summary (count, top role, partners) counts only those orgs.

use std::collections::HashMap;

use entity::prelude::AppAdmins;
use entity::users::UserStatus;
use entity::{app_admin_scope_orgs, app_admins, org_members, users};
use oxy_access::staff::grant_expiry;
use oxy_surface_core::pagination::trim_overfetch;
use sea_orm::{
    ColumnTrait, DatabaseConnection, DbErr, EntityTrait, ExprTrait, FromQueryResult,
    PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Select,
};
use uuid::Uuid;

use super::dto::{AdminUserRow, ListUsersQuery, PlatformGrantRef};
use super::page_lookups::{PageSummaries, narrow_by_filter};

/// Why the directory could not be listed. The handler maps each to its status.
#[derive(Debug)]
pub(super) enum DirectoryError {
    /// An unknown `?status=` or `?filter=`, so a typo cannot quietly list everyone.
    BadRequest,
    Db(DbErr),
}

/// One page of the directory, with what the `Link` header and the total need.
pub(super) struct DirectoryPage {
    pub(super) rows: Vec<AdminUserRow>,
    pub(super) has_more: bool,
    pub(super) total: u64,
    /// The 0-indexed page this is.
    pub(super) page: u64,
}

/// `(page, page_size)`, CLAMPED AT BOTH ENDS. `?page_size=0` past a top-only clamp is an
/// infinite pagination loop, not an empty page: the offset stays 0 on every page while
/// `page + 1` keeps advancing, so every request answers `[]` with a link to the next
/// one. See `oxy_surface_core::pagination`.
///
/// `Ord::clamp` is spelled out for the same reason the `min` was: `ExprTrait` (in scope
/// for the query builders below) blanket-implements its own on every `Into<Expr>` type.
fn page_params(q: &ListUsersQuery) -> (u64, u64) {
    let page = q.page.unwrap_or(0);
    let page_size = Ord::clamp(q.page_size.unwrap_or(50), 1, 200);
    (page, page_size)
}

/// The directory page `q` asks for, as the caller's `reach` sees it (`None` = unbounded).
pub(super) async fn list_directory(
    db: &DatabaseConnection,
    reach: Option<&[Uuid]>,
    q: &ListUsersQuery,
) -> Result<DirectoryPage, DirectoryError> {
    let (page, page_size) = page_params(q);
    let Some(query) = filtered_users(db, q, reach).await? else {
        // Empty and final — but still a page, so the response carries `rel="first"`. A
        // paginated endpoint that answers with NO `Link` is indistinguishable from one
        // that never paged, and a client would rightly warn that it cannot tell whether
        // it saw everything.
        return Ok(DirectoryPage {
            rows: Vec::new(),
            has_more: false,
            total: 0,
            page,
        });
    };

    // The same filtered query, counted before the page is cut: the total a pager states.
    let total = query.clone().count(db).await.map_err(DirectoryError::Db)?;

    // `page_size + 1`: the extra row is how the `Link: rel="next"` knows there is a next
    // page, without a second COUNT(*) that could disagree with this one.
    // `trim_overfetch` drops it again before anything sees it.
    let mut rows = query
        .offset(page.saturating_mul(page_size))
        .limit(page_size + 1)
        .all(db)
        .await
        .map_err(DirectoryError::Db)?;
    let has_more = trim_overfetch(&mut rows, page_size);
    let rows = rows_with_summaries(db, rows, reach)
        .await
        .map_err(DirectoryError::Db)?;
    Ok(DirectoryPage {
        rows,
        has_more,
        total,
        page,
    })
}

/// The users `reach` may list, narrowed by every filter in `q`. `None` when the role
/// filter matches no grant holder: the page is empty and final.
async fn filtered_users(
    db: &DatabaseConnection,
    q: &ListUsersQuery,
    reach: Option<&[Uuid]>,
) -> Result<Option<Select<users::Entity>>, DirectoryError> {
    // `id` breaks ties, so a page boundary between two users who last signed in at the
    // same instant (a seed, an import) cannot list one of them twice and the other never.
    let mut query = users::Entity::find()
        .order_by_desc(users::Column::LastLoginAt)
        .order_by_desc(users::Column::Id);
    if let Some(orgs) = reach {
        query = query.filter(users::Column::Id.in_subquery(members_of(orgs)));
    }
    query = search_filter(query, q.search.as_deref());
    query = status_filter(query, q.status.as_deref())?;
    if let Some(role) = q.role.as_ref().filter(|s| !s.trim().is_empty()) {
        match role_filter(db, query, role.trim()).await? {
            Some(narrowed) => query = narrowed,
            None => return Ok(None),
        }
    }
    narrow_by_filter(query, q.filter.as_deref())
        .map(Some)
        .map_err(|_| DirectoryError::BadRequest)
}

fn search_filter(query: Select<users::Entity>, search: Option<&str>) -> Select<users::Entity> {
    let Some(needle) = search.filter(|s| !s.trim().is_empty()) else {
        return query;
    };
    let like = format!("%{}%", needle.trim());
    query.filter(
        sea_orm::Condition::any()
            .add(users::Column::Email.contains(like.as_str()))
            .add(users::Column::Name.contains(like.as_str())),
    )
}

fn status_filter(
    query: Select<users::Entity>,
    status: Option<&str>,
) -> Result<Select<users::Entity>, DirectoryError> {
    let Some(status_str) = status.filter(|s| !s.is_empty()) else {
        return Ok(query);
    };
    let status = UserStatus::from_str(status_str).map_err(|_| DirectoryError::BadRequest)?;
    Ok(query.filter(users::Column::Status.eq(status)))
}

/// `?role=`: `staff` selects any platform grant, anything else one role. An unknown role
/// yields an empty allow-list, so the page comes back empty rather than unfiltered: a
/// filter that silently stops filtering is worse than one that shows nothing.
async fn role_filter(
    db: &DatabaseConnection,
    query: Select<users::Entity>,
    role: &str,
) -> Result<Option<Select<users::Entity>>, DirectoryError> {
    let wanted = match role {
        // Any grant, whatever its role — "show me everyone with console access".
        "staff" => None,
        r => Some(r),
    };
    let emails = emails_with_platform_role(db, wanted)
        .await
        .map_err(DirectoryError::Db)?;
    if emails.is_empty() {
        return Ok(None);
    }
    // LOWER() on both sides: grant emails are normalised at write time, `users.email`
    // is not, so a mixed-case staff address matched nothing and vanished from the
    // Staff filter — which this change just made the rail's primary navigation.
    Ok(Some(
        query.filter(
            sea_orm::sea_query::Expr::expr(sea_orm::sea_query::Func::lower(
                sea_orm::sea_query::Expr::col(users::Column::Email),
            ))
            .is_in(emails),
        ),
    ))
}

/// The page's rows as directory rows. Pre-aggregates the per-row lookups: one
/// IN (...) GROUP BY query for org_count, one IN (...) query for the is_app_admin
/// set. Avoids the O(N) round-trips a per-row loop hit on every page render.
async fn rows_with_summaries(
    db: &DatabaseConnection,
    rows: Vec<users::Model>,
    reach: Option<&[Uuid]>,
) -> Result<Vec<AdminUserRow>, DbErr> {
    let user_ids: Vec<Uuid> = rows.iter().map(|u| u.id).collect();
    // Platform standing is keyed by ADDRESS. A label falls back to `name`,
    // which is not unique, so a user named after a staff address would be
    // listed as staff. Matches the fix already applied in `get_user_detail`.
    let emails_lower: Vec<String> = rows
        .iter()
        .filter_map(|u| u.email.as_deref().map(str::to_ascii_lowercase))
        .collect();
    let grant_map = lookup_platform_grants_in(db, &emails_lower).await?;
    // The org-owned summaries, each one IN (...) lookup — still O(1) per page, no N+1.
    let summaries = PageSummaries::load(db, &user_ids, reach).await?;

    Ok(rows
        .into_iter()
        .map(|u| {
            // `Option`, not a blank string. A user with no address holds no
            // platform standing, and saying that with `None` beats a `""` needle
            // that happens not to match anything in the map — the same reasoning
            // that made `is_oxy_owner` refuse a blank. Also collapses three
            // lookups of the same key into one.
            let grant = u
                .email
                .as_deref()
                .map(str::to_ascii_lowercase)
                .and_then(|e| grant_map.get(&e));
            summaries.row(u, grant)
        })
        .collect())
}

#[derive(FromQueryResult)]
pub(super) struct EmailRow {
    email: String,
}

/// `SELECT user_id FROM org_members WHERE org_id IN (orgs)` — the users a grant bounded
/// to `orgs` may list. An empty `orgs` matches no one.
pub(super) fn members_of(orgs: &[Uuid]) -> sea_orm::sea_query::SelectStatement {
    sea_orm::sea_query::Query::select()
        .column(org_members::Column::UserId)
        .from(org_members::Entity)
        .and_where(org_members::Column::OrgId.is_in(orgs.to_vec()))
        .to_owned()
}

/// Platform grants for a page of emails, keyed by lowercased email.
///
/// Typed entity query rather than the hand-built `IN (...)` this replaced: the
/// statement now selects `role` and `scope_all` as well, and raw SQL is exactly what
/// survives a schema change without complaining. One query for the page, plus one for
/// the scope rows of whichever grants are bounded — still O(1) per page.
pub(super) async fn lookup_platform_grants_in(
    db: &sea_orm::DatabaseConnection,
    emails: &[String],
) -> Result<HashMap<String, PlatformGrantRef>, sea_orm::DbErr> {
    if emails.is_empty() {
        return Ok(HashMap::new());
    }
    let grants = live_grants(
        db,
        AppAdmins::find()
            .filter(app_admins::Column::Email.is_in(emails.to_vec()))
            .all(db)
            .await?,
    )
    .await?;

    // Count scope rows only for the bounded grants — usually none on a page.
    let bounded: Vec<Uuid> = grants
        .iter()
        .filter(|g| !g.scope_all)
        .map(|g| g.id)
        .collect();
    let mut scope_counts: HashMap<Uuid, usize> = HashMap::new();
    if !bounded.is_empty() {
        for row in app_admin_scope_orgs::Entity::find()
            .filter(app_admin_scope_orgs::Column::AppAdminId.is_in(bounded))
            .all(db)
            .await?
        {
            *scope_counts.entry(row.app_admin_id).or_default() += 1;
        }
    }

    Ok(grants
        .into_iter()
        .map(|g| {
            let scope_org_count = scope_counts.get(&g.id).copied().unwrap_or(0);
            (
                g.email.to_ascii_lowercase(),
                PlatformGrantRef {
                    role: g.role,
                    scope_all: g.scope_all,
                    scope_org_count,
                },
            )
        })
        .collect())
}

/// Grants that have not reached their end date. An ended grant holds no standing
/// (`oxy_access::globals` drops it), so the directory must not badge its holder as staff.
async fn live_grants(
    db: &sea_orm::DatabaseConnection,
    grants: Vec<app_admins::Model>,
) -> Result<Vec<app_admins::Model>, sea_orm::DbErr> {
    let ends = grant_expiry::all_expiries(db).await?;
    let now = chrono::Utc::now();
    Ok(grants
        .into_iter()
        .filter(|g| !grant_expiry::is_expired(ends.get(&g.id).copied(), now))
        .collect())
}

/// Emails holding a platform grant, for the `?role=` pre-pagination filter.
///
/// Filtering must narrow the query BEFORE `offset`/`limit`, or pages come back
/// short and the count is a lie — so this reads the (small) grant table first and
/// feeds the result back as a `WHERE email IN (...)`, rather than filtering the
/// assembled rows after the fact.
pub(super) async fn emails_with_platform_role(
    db: &sea_orm::DatabaseConnection,
    role: Option<&str>,
) -> Result<Vec<String>, sea_orm::DbErr> {
    let mut q = AppAdmins::find();
    if let Some(role) = role {
        q = q.filter(app_admins::Column::Role.eq(role));
    }
    Ok(live_grants(db, q.all(db).await?)
        .await?
        .into_iter()
        .map(|g| g.email.to_ascii_lowercase())
        .collect())
}

pub(super) fn sql_placeholders(n: usize) -> String {
    (1..=n)
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(", ")
}
