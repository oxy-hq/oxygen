//! The staff console's org and workspace directories: how `/admin/orgs-meta` and
//! `/admin/workspaces-meta` narrow and order, and what `/admin/orgs-meta/summary` counts.
//!
//! Both lists page with OFFSET, so both need a **total** order, and the org list's every
//! narrowing happens here in SQL: the tenant browser pages through the directory as its
//! column scrolls and no longer holds all of it to filter or count.

use axum::Json;
use axum::extract::Query;
use axum::http::StatusCode;
use entity::{org_members, organizations, workspaces};
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_platform::db::establish_connection;
use oxy_server_authz::staff::admin_scope::AdminScope;
use sea_orm::{
    ColumnTrait, DatabaseBackend, EntityTrait, FromQueryResult, PaginatorTrait, QueryFilter,
    QueryOrder, Statement,
};
use serde::Serialize;
use uuid::Uuid;

use super::orgs::ListMetaQuery;

/// The directory's base query, in a **total** order.
///
/// `created_at` alone is not one: a batch provision (or a test fixture) lands rows in
/// the same microsecond, Postgres is then free to order the ties differently per
/// statement, and OFFSET paging over them repeats one row on page 2 and never shows
/// another. The id breaks every tie, so a page boundary falls in the same place twice.
pub(super) fn workspace_list() -> sea_orm::Select<workspaces::Entity> {
    workspaces::Entity::find()
        .order_by_desc(workspaces::Column::CreatedAt)
        .order_by_asc(workspaces::Column::Id)
}

/// The directory's query: scope, narrowing and a **total** order, ahead of any paging.
///
/// Every narrowing the tenant browser offers happens here, in SQL, because the browser
/// no longer holds the whole list: it pages through it as the column scrolls. A filter
/// applied in the browser to a page would answer "which of the first 100 are empty",
/// which is the wrong question asked confidently.
///
/// **Ordered by name, then id.** Two orgs may share a name (only the slug is unique),
/// and Postgres orders ties however the plan likes, so OFFSET paging on name alone can
/// show one of them twice and the other never.
pub(super) fn org_directory(
    q: &ListMetaQuery,
    reach: Option<Vec<Uuid>>,
) -> Result<sea_orm::Select<organizations::Entity>, StatusCode> {
    let mut query = organizations::Entity::find()
        .order_by_asc(organizations::Column::Name)
        .order_by_asc(organizations::Column::Id);
    if let Some(orgs) = reach {
        query = query.filter(organizations::Column::Id.is_in(orgs));
    }
    if let Some(kind) = q.kind.as_deref().filter(|k| !k.is_empty()) {
        query = query.filter(by_kind(kind)?);
    }
    if let Some(filter) = q.filter.as_deref().filter(|f| !f.is_empty()) {
        query = query.filter(by_filter(filter)?);
    }
    if let Some(partner) = q.partner {
        query = query.filter(organizations::Column::Id.in_subquery(managed_by(Some(partner))));
    }
    if let Some(needle) = q.search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        query = query.filter(name_or_slug_like(needle));
    }
    Ok(query)
}

/// `customers` (no partner grant) or `partners` (holds one).
fn by_kind(kind: &str) -> Result<sea_orm::sea_query::SimpleExpr, StatusCode> {
    use sea_orm::sea_query::Query;
    let partner_orgs = Query::select()
        .column(entity::partner_grants::Column::OrgId)
        .from(entity::partner_grants::Entity)
        .to_owned();
    match kind {
        "customers" => Ok(organizations::Column::Id.not_in_subquery(partner_orgs)),
        "partners" => Ok(organizations::Column::Id.in_subquery(partner_orgs)),
        _ => Err(StatusCode::BAD_REQUEST),
    }
}

/// `managed` (a partner operates it), `direct` (none does) or `empty` (no members).
fn by_filter(filter: &str) -> Result<sea_orm::sea_query::SimpleExpr, StatusCode> {
    use sea_orm::sea_query::Query;
    match filter {
        "managed" => Ok(organizations::Column::Id.in_subquery(managed_by(None))),
        "direct" => Ok(organizations::Column::Id.not_in_subquery(managed_by(None))),
        "empty" => Ok(organizations::Column::Id.not_in_subquery(
            Query::select()
                .column(org_members::Column::OrgId)
                .from(org_members::Entity)
                .to_owned(),
        )),
        _ => Err(StatusCode::BAD_REQUEST),
    }
}

/// The orgs a partner manages — any partner, or the one named.
fn managed_by(partner: Option<Uuid>) -> sea_orm::sea_query::SelectStatement {
    use sea_orm::sea_query::{Expr, ExprTrait, Query};
    let mut sub = Query::select()
        .column(entity::partner_orgs::Column::ManagedOrgId)
        .from(entity::partner_orgs::Entity)
        .to_owned();
    if let Some(p) = partner {
        sub.and_where(Expr::col(entity::partner_orgs::Column::PartnerOrgId).eq(p));
    }
    sub
}

/// Case-insensitive, as the browser's own filter box always was: an operator types
/// "acme" for "Acme Corp". A plain LIKE would have made the move to the server quietly
/// lose every capitalised name.
fn name_or_slug_like(needle: &str) -> sea_orm::Condition {
    use sea_orm::sea_query::{Expr, ExprTrait, Func};
    let like = format!("%{}%", needle.to_lowercase());
    let lower =
        |c: organizations::Column| Expr::expr(Func::lower(Expr::col((organizations::Entity, c))));
    sea_orm::Condition::any()
        .add(lower(organizations::Column::Name).like(like.as_str()))
        .add(lower(organizations::Column::Slug).like(like.as_str()))
}

/// What the tenant browser states about the whole directory, counted by the server.
///
/// The browser pages the list, so it can no longer count it: these are the totals its
/// header and its filter chips show, computed over the caller's scope in one statement.
#[derive(Serialize, Debug, PartialEq)]
pub struct OrgDirectorySummary {
    /// Customer orgs: every org that holds no partner grant.
    pub customers: i64,
    /// Customer orgs a partner manages.
    pub managed: i64,
    /// Customer orgs with no members.
    pub empty: i64,
    /// Orgs that hold a partner grant.
    pub partners: i64,
    /// Orgs the list would return for the same `search` / `kind` / `filter` /
    /// `partner` — what a paged column counts "N of M" against.
    pub matching: u64,
}

/// The one-statement half of [`OrgDirectorySummary`].
#[derive(FromQueryResult)]
struct DirectoryCounts {
    customers: i64,
    managed: i64,
    empty: i64,
    partners: i64,
}

/// `GET /admin/orgs-meta/summary` — the directory's counts, scoped like the list.
///
/// Takes the list's narrowing too: `matching` counts what `/admin/orgs-meta` would
/// return for it, from the same query, so the two cannot disagree.
pub async fn org_directory_summary(
    AuthenticatedUserExtractor(_): AuthenticatedUserExtractor,
    scope: AdminScope,
    Query(q): Query<ListMetaQuery>,
) -> Result<Json<OrgDirectorySummary>, StatusCode> {
    let db = establish_connection().await.map_err(internal)?;
    let reach = scope.org_vec();
    let matching = org_directory(&q, reach.clone())?
        .count(&db)
        .await
        .map_err(internal)?;
    let (scoped, values): (String, Vec<sea_orm::Value>) = match reach {
        // A grant that names no org reaches nothing; `IN ()` is not SQL.
        Some(orgs) if orgs.is_empty() => {
            return Ok(Json(OrgDirectorySummary {
                customers: 0,
                managed: 0,
                empty: 0,
                partners: 0,
                matching: 0,
            }));
        }
        Some(orgs) => (
            format!("WHERE o.id IN ({})", sql_placeholders(orgs.len())),
            orgs.into_iter().map(Into::into).collect(),
        ),
        None => (String::new(), vec![]),
    };
    let sql = format!(
        "SELECT \
           COUNT(*) FILTER (WHERE NOT o.is_partner) AS customers, \
           COUNT(*) FILTER (WHERE NOT o.is_partner AND o.is_managed) AS managed, \
           COUNT(*) FILTER (WHERE NOT o.is_partner AND NOT o.has_members) AS empty, \
           COUNT(*) FILTER (WHERE o.is_partner) AS partners \
         FROM ( \
           SELECT org.id, \
             EXISTS (SELECT 1 FROM partner_grants g WHERE g.org_id = org.id) AS is_partner, \
             EXISTS (SELECT 1 FROM partner_orgs p WHERE p.managed_org_id = org.id) AS is_managed, \
             EXISTS (SELECT 1 FROM org_members m WHERE m.org_id = org.id) AS has_members \
           FROM organizations org \
         ) o {scoped}"
    );
    let counts = DirectoryCounts::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .one(&db)
    .await
    .map_err(internal)?
    .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(OrgDirectorySummary {
        customers: counts.customers,
        managed: counts.managed,
        empty: counts.empty,
        partners: counts.partners,
        matching,
    }))
}

fn sql_placeholders(n: usize) -> String {
    (1..=n)
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn internal<E: std::fmt::Display>(e: E) -> StatusCode {
    tracing::error!("admin directories internal error: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}

#[cfg(test)]
mod tests {
    use super::*;
    use sea_orm::QueryTrait;

    fn directory_sql(q: ListMetaQuery) -> String {
        org_directory(&q, None)
            .expect("a known query")
            .build(DatabaseBackend::Postgres)
            .to_string()
    }

    #[test]
    fn the_directory_order_is_total() {
        let sql = directory_sql(ListMetaQuery::default());
        assert!(
            sql.ends_with(r#"ORDER BY "organizations"."name" ASC, "organizations"."id" ASC"#),
            "{sql}"
        );
    }

    #[test]
    fn the_directory_search_ignores_case_on_name_and_slug() {
        let sql = directory_sql(ListMetaQuery {
            search: Some("  Acme ".into()),
            ..Default::default()
        });
        assert!(
            sql.contains(r#"LOWER("organizations"."name") LIKE '%acme%'"#),
            "{sql}"
        );
        assert!(
            sql.contains(r#"LOWER("organizations"."slug") LIKE '%acme%'"#),
            "{sql}"
        );
    }

    #[test]
    fn the_directory_narrows_in_sql_before_paging() {
        let customers = directory_sql(ListMetaQuery {
            kind: Some("customers".into()),
            ..Default::default()
        });
        assert!(
            customers
                .contains(r#""organizations"."id" NOT IN (SELECT "org_id" FROM "partner_grants")"#),
            "{customers}"
        );
        let managed = directory_sql(ListMetaQuery {
            filter: Some("managed".into()),
            ..Default::default()
        });
        assert!(
            managed.contains(
                r#""organizations"."id" IN (SELECT "managed_org_id" FROM "partner_orgs")"#
            ),
            "{managed}"
        );
        let direct = directory_sql(ListMetaQuery {
            filter: Some("direct".into()),
            ..Default::default()
        });
        assert!(
            direct.contains(r#"NOT IN (SELECT "managed_org_id""#),
            "{direct}"
        );
        let empty = directory_sql(ListMetaQuery {
            filter: Some("empty".into()),
            ..Default::default()
        });
        assert!(
            empty.contains(r#"NOT IN (SELECT "org_id" FROM "org_members")"#),
            "{empty}"
        );
        let partner = Uuid::nil();
        let by_partner = directory_sql(ListMetaQuery {
            partner: Some(partner),
            ..Default::default()
        });
        assert!(
            by_partner.contains(&format!(r#"WHERE "partner_org_id" = '{partner}'"#)),
            "{by_partner}"
        );
    }

    #[test]
    fn an_unknown_narrowing_is_a_bad_request_not_everything() {
        for q in [
            ListMetaQuery {
                kind: Some("vendors".into()),
                ..Default::default()
            },
            ListMetaQuery {
                filter: Some("abandoned".into()),
                ..Default::default()
            },
        ] {
            assert_eq!(org_directory(&q, None).err(), Some(StatusCode::BAD_REQUEST));
        }
    }

    #[test]
    fn the_workspace_directory_order_is_total() {
        let sql = workspace_list()
            .build(DatabaseBackend::Postgres)
            .to_string();
        assert!(
            sql.ends_with(r#"ORDER BY "workspaces"."created_at" DESC, "workspaces"."id" ASC"#),
            "{sql}"
        );
    }
}
