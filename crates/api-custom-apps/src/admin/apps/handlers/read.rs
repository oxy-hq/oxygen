//! The registry list, a person's own apps, and one app's detail.

use std::collections::{HashMap, HashSet};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use entity::prelude::{AppBuilds, Apps, OrgMembers, Organizations};
use entity::{apps, org_members};
use oxy_access::staff::admin_scope::AdminScope;
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_platform::db::establish_connection;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QuerySelect};
use uuid::Uuid;

use crate::admin::apps::dto::*;
use crate::admin::apps::ops::*;

use crate::admin::apps::dto::ListAppsQuery;
// `pub`: the extracted `oxy-api-partner-console` surface publishes/unpublishes a
// client's app through these.
// `pub`, beside `publish_one`: whoever calls it says who records the audit row.

/// Ceiling on `list_apps` page size — bounds the per-page batched lookups
/// (org slugs, promoter emails, last-active, manifests) so a caller-supplied
/// `?limit=` can't turn one admin request into an unbounded scan.
const MAX_LIST_LIMIT: u64 = 200;

pub async fn list_apps(
    State(sink): State<std::sync::Arc<dyn oxy_custom_apps::usage_airhouse::UsageSink>>,
    scope: AdminScope,
    Query(q): Query<ListAppsQuery>,
) -> Result<Json<ListAppsResponse>, StatusCode> {
    list_apps_scoped((q, scope.org_vec()), sink.as_ref()).await
}

/// The registry list, with an explicit org filter — `None` for a grant with no scope.
///
/// Split from [`list_apps`] so the filter can be exercised without an HTTP principal:
/// handing a test a synthetic `AuthenticatedUser` to satisfy the extractor would
/// fabricate a principal, and fabricated principals are how authorization models start
/// lying.
pub async fn list_apps_scoped(
    (q, scope): (ListAppsQuery, Option<Vec<Uuid>>),
    sink: &dyn oxy_custom_apps::usage_airhouse::UsageSink,
) -> Result<Json<ListAppsResponse>, StatusCode> {
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("DB connection error: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    // Clamp the caller-supplied page size — the per-page batched lookups below
    // scale with it, so an unbounded `?limit=` shouldn't be operator-tunable.
    let limit = q.limit.clamp(1, MAX_LIST_LIMIT);
    // Sort by `updated_at` DESC so the most recently touched apps
    // (whether that's a sync, a config edit, or a publish) sit at the
    // top of the page. Pairs with the frontend's `useInfiniteQuery`
    // so "load more" walks back in time from the most recent.
    //
    // **This is where scope lives.** `platform_cap_guard` proved the caller may use
    // this section; it deliberately did not check scope, because the platform resource
    // has no org to check against. A bounded grant is enforced here, as a row filter —
    // capabilities gate verbs, scope filters rows. Applied BEFORE the limit/offset so
    // paging walks the caller's own registry rather than paging a global list and
    // discarding most of it.
    let query = crate::admin::apps::registry::registry_query(&q, scope)?;
    // The count and the page are independent reads: ask for both at once rather than
    // paying two round trips back to back on every registry request.
    let page_query = query.clone().limit(Some(limit)).offset(q.offset);
    let (total, rows) = tokio::join!(
        crate::admin::apps::registry::registry_total(&db, &query, &q),
        page_query.all(&db)
    );
    let total = total?;
    let rows = rows.map_err(|e| {
        tracing::error!("Failed to list apps: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let returned = rows.len() as u64;
    let items = page_items(&db, rows, sink).await?;
    // `next_offset` only exists when the page came back full — short
    // pages are the tail of the dataset and signal "stop fetching" to
    // the client without a separate `total` count query.
    let next_offset = (returned >= limit).then_some(q.offset + returned);
    Ok(Json(ListAppsResponse {
        items,
        next_offset,
        total,
    }))
}

/// The per-row extras of one registry page, each loaded in one batched query.
struct PageExtras {
    last_active: HashMap<Uuid, chrono::DateTime<chrono::FixedOffset>>,
    promoter_by_app: HashMap<Uuid, Uuid>,
    promoter_emails: HashMap<Uuid, String>,
    unsourced: HashSet<Uuid>,
    live_publishers: HashMap<Uuid, LivePublisher>,
    icon_art: HashMap<Uuid, (Option<String>, Option<String>)>,
}

impl PageExtras {
    fn apply(&mut self, item: &mut AppResponse) {
        item.source_unrecorded = self.unsourced.contains(&item.id);
        item.live_published_via =
            live_published_via(self.live_publishers.get(&item.id)).map(str::to_string);
        if let Some(ts) = self.last_active.get(&item.id) {
            item.last_active_at = Some(ts.to_rfc3339());
        }
        item.last_promoted_by_email = self
            .promoter_by_app
            .get(&item.id)
            .and_then(|pid| self.promoter_emails.get(pid).cloned());
        if let Some((icon, art)) = self.icon_art.remove(&item.id) {
            item.icon_url = icon;
            item.art_url = art;
        }
    }
}

/// Load the page's extras and fold them into its rows' responses.
async fn page_items(
    db: &DatabaseConnection,
    rows: Vec<apps::Model>,
    sink: &dyn oxy_custom_apps::usage_airhouse::UsageSink,
) -> Result<Vec<AppResponse>, StatusCode> {
    // Two waves of batched reads, each wave concurrent. They used to run one after
    // another — eight round trips, one of them to Airhouse — and the registry page paid
    // for every one of them in sequence. The first wave needs only the rows; the second
    // needs the environments (and icon/art the org slugs) the first one loaded.
    //
    // The builds each app's environments serve come in ONE query. Fail-soft like the
    // other batched extras: the page loses badges and pictures, not rows.
    let (org_slugs, last_active, (promoter_by_app, promoter_emails), environments) = tokio::join!(
        org_slugs_for(db, &rows),
        last_active_for_page(db, &rows, sink),
        promoters_for_page(db, &rows),
        environment_builds_for_page(db, &rows),
    );
    let org_slugs = org_slugs.map_err(|e| {
        tracing::error!("Failed to load org slugs for apps list: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    // Manifest-derived icon/art for the whole page in ONE batched query — same
    // N+1-avoidance as the promoter/last-active lookups.
    let (unsourced, live_publishers, icon_art) = tokio::join!(
        unsourced_for_page(db, &rows, &environments),
        live_publishers_for_page(db, &rows, &environments),
        icon_art_by_app(db, &rows, &org_slugs, &environments),
    );
    let mut extras = PageExtras {
        last_active,
        promoter_by_app,
        promoter_emails,
        unsourced,
        live_publishers,
        icon_art,
    };
    let mut items = rows_to_responses(rows, &org_slugs);
    for item in items.iter_mut() {
        extras.apply(item);
    }
    Ok(items)
}

/// Batch-load last-active timestamps for the page (single query;
/// N+1 would be brutal on an org with 100+ apps). Failures fall
/// back to `None` — the list page should never 500 because the
/// tracking table is unavailable.
async fn last_active_for_page(
    db: &DatabaseConnection,
    rows: &[apps::Model],
    sink: &dyn oxy_custom_apps::usage_airhouse::UsageSink,
) -> HashMap<Uuid, chrono::DateTime<chrono::FixedOffset>> {
    let page: Vec<oxy_custom_apps::usage_reads::ReportApp> = rows
        .iter()
        .map(|r| oxy_custom_apps::usage_reads::ReportApp {
            app_id: r.id,
            workspace_id: r.project_id,
        })
        .collect();
    crate::custom_apps_activity::last_active_at_by_app(
        oxy_custom_apps::usage_reads::Reads { db, sink },
        &page,
    )
    .await
    .unwrap_or_else(|e| {
        tracing::warn!("last_active_at_by_app failed (filling Nones): {e}");
        Default::default()
    })
}

/// Map each app → its last promoter, then resolve those user ids to emails
/// in one query (same N+1-avoidance as last_active). A failed lookup falls
/// back to no attribution rather than 500ing the list.
async fn promoters_for_page(
    db: &DatabaseConnection,
    rows: &[apps::Model],
) -> (HashMap<Uuid, Uuid>, HashMap<Uuid, String>) {
    let promoter_by_app: HashMap<Uuid, Uuid> = rows
        .iter()
        .filter_map(|r| r.last_promoted_by.map(|p| (r.id, p)))
        .collect();
    let promoter_emails = emails_by_user_id(db, promoter_by_app.values().copied().collect())
        .await
        .unwrap_or_else(|e| {
            tracing::warn!("promoter email lookup failed (no attribution): {e}");
            Default::default()
        });
    (promoter_by_app, promoter_emails)
}

/// Which apps are serving a build with no traceable source. Same batched
/// shape, same fail-soft posture: an operator losing the warning is far
/// better than the list 500ing over it.
async fn unsourced_for_page(
    db: &DatabaseConnection,
    rows: &[apps::Model],
    environments: &EnvironmentsByApp,
) -> HashSet<Uuid> {
    unsourced_active_build_apps(db, rows, environments)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!("unsourced_active_build_apps failed (no warnings shown): {e}");
            Default::default()
        })
}

/// Who published each live build — same batched shape, same fail-soft posture.
async fn live_publishers_for_page(
    db: &DatabaseConnection,
    rows: &[apps::Model],
    environments: &EnvironmentsByApp,
) -> HashMap<Uuid, LivePublisher> {
    live_build_publishers(db, rows, environments)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!("live_build_publishers failed (no CI badges shown): {e}");
            Default::default()
        })
}

/// How an app's live build was published, for the list's "Not from CI" badge:
/// `"ci"` for trusted-publishing CI, `"person"` for anyone else, `None` when
/// there is nothing to say.
///
/// `live` is the live build's publisher — `None` means no live build.
///
/// Trusted-publishing CI, and only it, stamps `app_builds.published_via` (the
/// OIDC-verified workflow identity) and leaves `published_by` NULL: the machine
/// principal has no `users` row to point at. Every other path — a session, or
/// a long-lived publish token, which authenticates as the human who minted it —
/// records a real user, so a CI job holding such a token reads as `"person"`.
/// Intended: it is not the path the availability guidelines ask for. A build
/// naming neither (it predates both columns, or was seeded) says nothing.
pub(super) fn live_published_via(live: Option<&LivePublisher>) -> Option<&'static str> {
    let live = live?;
    if live.via.is_some() {
        Some("ci")
    } else if live.by.is_some() {
        Some("person")
    } else {
        None
    }
}

/// Who published an app's live build: `app_builds.published_by` (a user) and
/// `app_builds.published_via` (a trusted-publishing identity).
#[derive(Debug, Default)]
pub(super) struct LivePublisher {
    pub(super) by: Option<Uuid>,
    pub(super) via: Option<String>,
}

/// `app id → publisher` of its live build, for every app on the page that
/// has one — ONE `IN` query, like `unsourced_active_build_apps`.
///
/// Only production's pointer, not that helper's staging fallback:
/// the question is how the build in front of users got there, and a draft is
/// in front of nobody. `select_only`, because `app_builds` carries the
/// `manifest_json` blob.
async fn live_build_publishers(
    db: &sea_orm::DatabaseConnection,
    rows: &[apps::Model],
    environments: &EnvironmentsByApp,
) -> Result<std::collections::HashMap<Uuid, LivePublisher>, sea_orm::DbErr> {
    use entity::app_builds::Column as BuildCol;

    // app_builds.id → the app whose live pointer names it.
    let build_to_app: std::collections::HashMap<Uuid, Uuid> = rows
        .iter()
        .filter_map(|r| environments.get(&r.id)?.production.map(|b| (b, r.id)))
        .collect();
    if build_to_app.is_empty() {
        return Ok(Default::default());
    }
    let builds: Vec<(Uuid, Option<Uuid>, Option<String>)> = AppBuilds::find()
        .select_only()
        .column(BuildCol::Id)
        .column(BuildCol::PublishedBy)
        .column(BuildCol::PublishedVia)
        .filter(BuildCol::Id.is_in(build_to_app.keys().copied().collect::<Vec<_>>()))
        .into_tuple()
        .all(db)
        .await?;
    Ok(builds
        .into_iter()
        .filter_map(|(build, by, via)| {
            build_to_app
                .get(&build)
                .map(|app| (*app, LivePublisher { by, via }))
        })
        .collect())
}

pub async fn list_my_apps(
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
) -> Result<Json<Vec<AppResponse>>, StatusCode> {
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("DB connection error: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;

    let memberships = OrgMembers::find()
        .filter(org_members::Column::UserId.eq(user.id))
        .all(&db)
        .await
        .map_err(|e| {
            tracing::error!("Failed to query memberships: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    // A grant-bound API token lists only the apps of the orgs its grants touch
    // — the same filter `GET /orgs` applies. A session, a legacy key and an
    // all-access token touch every org, so they list what they always did.
    let caller = oxy_access::Caller::from_user(&user);
    let org_ids: Vec<Uuid> = memberships
        .iter()
        .map(|m| m.org_id)
        .filter(|org_id| caller.touches_org(*org_id))
        .collect();
    if org_ids.is_empty() {
        return Ok(Json(vec![]));
    }

    // Customer-facing endpoint: only show published apps. Drafts live
    // in /admin/apps for staff.
    let rows = Apps::find()
        .filter(apps::Column::OrgId.is_in(org_ids))
        .filter(apps::Column::PublishedAt.is_not_null())
        .all(&db)
        .await
        .map_err(|e| {
            tracing::error!("Failed to query apps: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;

    let org_slugs = org_slugs_for(&db, &rows).await.map_err(|e| {
        tracing::error!("Failed to load org slugs for apps/mine: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    // Manifest-derived icon/art in ONE batched query (no N+1).
    let environments = environment_builds_for_page(&db, &rows).await;
    let mut icon_art = icon_art_by_app(&db, &rows, &org_slugs, &environments).await;
    let mut items = rows_to_responses(rows, &org_slugs);
    for item in items.iter_mut() {
        if let Some((icon, art)) = icon_art.remove(&item.id) {
            item.icon_url = icon;
            item.art_url = art;
        }
    }
    Ok(Json(items))
}

pub async fn get_app(
    scope: AdminScope,
    Path(id): Path<Uuid>,
) -> Result<Json<AppResponse>, StatusCode> {
    let db = establish_connection()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let row = Apps::find_by_id(id)
        .one(&db)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    scope.require(row.org_id)?;
    let org = Organizations::find_by_id(row.org_id)
        .one(&db)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
    // The app's `app_environments` rows, read once: production's build pins the
    // picture URLs, the manifests come from either build, and staging's build
    // is the `staging_url` link (`AppResponse::staging_url` / `staging_url_for`).
    // Degrades rather than failing the whole detail page: an optional link and
    // a picture aren't worth a 500 on an otherwise-loadable app.
    let env_builds = match served_environment_builds(&db, &row).await {
        Ok(env_builds) => Some(env_builds),
        Err(e) => {
            tracing::warn!(app_id = %row.id, "couldn't load app_environments: {e}");
            None
        }
    };
    let by_app: EnvironmentsByApp = env_builds.iter().map(|b| (row.id, b.clone())).collect();
    let manifests = crate::custom_apps_manifest::resolve_manifests_batch(
        &db,
        std::slice::from_ref(&row),
        &by_app,
    )
    .await;
    let (icon_url, art_url) = crate::workspace_custom_apps::icon_art_urls(
        manifests.get(&row.id),
        &org.slug,
        &row.slug,
        env_builds.as_ref().and_then(|b| b.production),
    );
    let staging_url = env_builds
        .as_ref()
        .and_then(|b| staging_url_for(&org.slug, &row.slug, b));
    let mut resp = AppResponse::from_model_with_org(row, &org.slug);
    resp.icon_url = icon_url;
    resp.art_url = art_url;
    resp.staging_url = staging_url;
    Ok(Json(resp))
}

/// The builds `row` serves: its own pointers, or for a catalog install its
/// catalog app's (`oxy_custom_apps::catalog`), so an install's detail pins its
/// pictures and links its draft the way its served page does.
async fn served_environment_builds(
    db: &sea_orm::DatabaseConnection,
    row: &apps::Model,
) -> Result<crate::custom_apps_env_resolve::EnvironmentBuilds, sea_orm::DbErr> {
    let own = crate::custom_apps_env_resolve::load_environment_builds(db, row).await?;
    Ok(oxy_custom_apps::catalog::serving_builds(db, row, &own)
        .await?
        .environments)
}
