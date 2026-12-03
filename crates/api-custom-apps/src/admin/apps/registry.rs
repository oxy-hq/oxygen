//! The registry's query and the browser's Organizations tier: how `GET /customer-apps`
//! narrows, orders and counts, and `GET /customer-apps/orgs`.
//!
//! Split from `handlers` so the list's narrowing is one testable function and the
//! per-org counts a route of their own, without growing the handler file.

use axum::Json;
use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;
use entity::prelude::Apps;
use entity::{apps, organizations};
use oxy_auth::extractor::AuthenticatedUserExtractor;
use oxy_platform::db::establish_connection;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Select};
use uuid::Uuid;

use super::dto::{AppOrgRow, ListAppsQuery};
use crate::CustomAppsState;
use oxy_server_authz::staff::org_filter::scope_org_filter;

/// The orgs that have apps, with counts: the browser's first tier, without walking the
/// registry to derive it.
pub(crate) fn routes() -> Router<CustomAppsState> {
    Router::new().route("/orgs", get(list_app_orgs))
}

/// How many apps match `q` across every page, so a partial list can say "100 of 4,210".
/// Counted over the same filtered query, before the page is cut. Not for a one-row `?id=`
/// read: the console polls that every minute and has no list.
pub(super) async fn registry_total(
    db: &DatabaseConnection,
    query: &Select<apps::Entity>,
    q: &ListAppsQuery,
) -> Result<Option<u64>, StatusCode> {
    use sea_orm::PaginatorTrait;
    if q.id.is_some() {
        return Ok(None);
    }
    let total = query.clone().count(db).await.map_err(|e| {
        tracing::error!("Failed to count apps: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    Ok(Some(total))
}

/// The registry's query: scope, narrowing and a **total** order, ahead of the page.
///
/// `updated_at` alone is not a total order — a batch publish touches many apps in one
/// transaction — and OFFSET paging over ties can repeat one app and skip another, so the
/// id breaks them. The same for names, which are not unique across orgs.
pub(super) fn registry_query(
    q: &ListAppsQuery,
    scope: Option<Vec<Uuid>>,
) -> Result<Select<apps::Entity>, StatusCode> {
    let mut query = ordered(q.order.as_deref())?;
    if let Some(orgs) = scope {
        query = query.filter(apps::Column::OrgId.is_in(orgs));
    }
    if let Some(id) = q.id {
        query = query.filter(apps::Column::Id.eq(id));
    }
    if let Some(org) = q.org.as_deref().filter(|o| !o.is_empty()) {
        query = query.filter(apps::Column::OrgId.in_subquery(org_by_slug(org)));
    }
    if let Some(slug) = q.slug.as_deref().filter(|s| !s.is_empty()) {
        query = query.filter(apps::Column::Slug.eq(slug));
    }
    if let Some(needle) = q.q.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        query = query.filter(name_or_slug_like(needle));
    }
    Ok(query)
}

/// The list's order, always total: `name` or most recently updated, then the id.
fn ordered(order: Option<&str>) -> Result<Select<apps::Entity>, StatusCode> {
    let query = match order.filter(|o| !o.is_empty()) {
        None | Some("updated") => Apps::find().order_by_desc(apps::Column::UpdatedAt),
        Some("name") => Apps::find().order_by_asc(apps::Column::Name),
        Some(_) => return Err(StatusCode::BAD_REQUEST),
    };
    Ok(query.order_by_asc(apps::Column::Id))
}

fn org_by_slug(slug: &str) -> sea_orm::sea_query::SelectStatement {
    use sea_orm::sea_query::{Expr, ExprTrait, Query};
    Query::select()
        .column(organizations::Column::Id)
        .from(organizations::Entity)
        .and_where(Expr::col(organizations::Column::Slug).eq(slug))
        .to_owned()
}

/// Case-insensitive, as an operator types it: "store" finds "Store Ops".
fn name_or_slug_like(needle: &str) -> sea_orm::Condition {
    use sea_orm::sea_query::{Expr, ExprTrait, Func};
    let like = format!("%{}%", needle.to_lowercase());
    let lower = |c: apps::Column| Expr::expr(Func::lower(Expr::col((apps::Entity, c))));
    sea_orm::Condition::any()
        .add(lower(apps::Column::Name).like(like.as_str()))
        .add(lower(apps::Column::Slug).like(like.as_str()))
}

/// `GET /customer-apps/orgs` — every org in scope that has an app, and how many.
///
/// The browser's Organizations tier used to be derived from the whole registry, which
/// meant walking every page of it before the first column could paint. This is one
/// GROUP BY, bounded by the number of orgs rather than of apps.
pub async fn list_app_orgs(
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
) -> Result<Json<Vec<AppOrgRow>>, StatusCode> {
    use sea_orm::{DatabaseBackend, FromQueryResult, Statement};
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("DB connection error: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let scope = scope_org_filter(&db, &user).await;
    let (scoped, values): (String, Vec<sea_orm::Value>) = match scope {
        Some(orgs) if orgs.is_empty() => return Ok(Json(vec![])),
        Some(orgs) => (
            format!(
                "WHERE a.org_id IN ({})",
                (1..=orgs.len())
                    .map(|i| format!("${i}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            orgs.into_iter().map(Into::into).collect(),
        ),
        None => (String::new(), vec![]),
    };
    let sql = format!(
        "SELECT o.id AS org_id, o.slug AS org_slug, o.name AS org_name, \
                COUNT(*)::bigint AS app_count, \
                COUNT(*) FILTER (WHERE a.published_at IS NOT NULL)::bigint AS published_count \
         FROM apps a JOIN organizations o ON o.id = a.org_id {scoped} \
         GROUP BY o.id, o.slug, o.name ORDER BY o.slug"
    );
    let rows = AppOrgRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(&db)
    .await
    .map_err(|e| {
        tracing::error!("Failed to list app orgs: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    Ok(Json(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry_sql(q: ListAppsQuery) -> String {
        use sea_orm::{DatabaseBackend, QueryTrait};
        registry_query(&q, None)
            .expect("a known query")
            .build(DatabaseBackend::Postgres)
            .to_string()
    }

    #[test]
    fn the_registry_order_is_total_either_way() {
        let recent = registry_sql(ListAppsQuery::default());
        assert!(
            recent.ends_with(r#"ORDER BY "apps"."updated_at" DESC, "apps"."id" ASC"#),
            "{recent}"
        );
        let by_name = registry_sql(ListAppsQuery {
            order: Some("name".into()),
            ..Default::default()
        });
        assert!(
            by_name.ends_with(r#"ORDER BY "apps"."name" ASC, "apps"."id" ASC"#),
            "{by_name}"
        );
    }

    #[test]
    fn the_registry_narrows_by_org_slug_and_search_in_sql() {
        let sql = registry_sql(ListAppsQuery {
            org: Some("acme".into()),
            slug: Some("store-ops".into()),
            q: Some(" Store ".into()),
            ..Default::default()
        });
        assert!(
            sql.contains(r#"IN (SELECT "id" FROM "organizations" WHERE "slug" = 'acme')"#),
            "{sql}"
        );
        assert!(sql.contains(r#""apps"."slug" = 'store-ops'"#), "{sql}");
        assert!(
            sql.contains(r#"LOWER("apps"."name") LIKE '%store%'"#),
            "{sql}"
        );
    }

    #[test]
    fn an_unknown_order_is_a_bad_request() {
        let q = ListAppsQuery {
            order: Some("worst".into()),
            ..Default::default()
        };
        assert_eq!(
            registry_query(&q, None).err(),
            Some(StatusCode::BAD_REQUEST)
        );
    }
}
