//! The staff Catalog page's API (`internal-docs/catalog-apps.md` §2.6): every
//! built-in app, its installs and their stores, and the switches that install
//! it.
//!
//! - `GET  /catalog` — every listed app, with each install in the grant's
//!   scope (its store's state, the build it is pinned to, the last error)
//!   and, for a *Default* app, the orgs that have none and why.
//! - `PUT  /{id}/catalog/default` — `{"default": bool}`. Turning it on, which
//!   only a grant that reaches every org may do, has the fleet-claimed sweep
//!   install the app into every org within its interval; turning it off
//!   installs no more and removes none. Audited: `app.catalog_default_set`.
//! - `POST /{id}/catalog/installs` — `{"org_id"}`: install into one org.
//!   Audited: `app.catalog_installed`.
//! - `POST /{id}/catalog/installs/{install_id}/refresh` — bring the install's
//!   store to production now, after an operator provisioned it.
//! - `POST /{id}/catalog/retire` — turn Default off, remove every install,
//!   then unlist. Each org's database keeps its records; files an install
//!   stored go with it, as for any app. Refused before anything is removed
//!   when any install is in an org the grant does not reach (`403`) or cannot
//!   be deleted (`409`). Audited: `app.catalog_retired`.
//!
//! Under the console's guard stack, like `catalog.rs`; the writes refuse a
//! sandbox agent token and a publish token, since installing serves code
//! into other orgs.

use std::collections::{HashMap, HashSet};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use entity::prelude::{Apps, CatalogApps, Organizations};
use entity::{apps, catalog_apps};
use oxy_authn::types::AppPublishTokenAuth;
use oxy_custom_apps::catalog::install_state::{self, StoreState};
use oxy_custom_apps::publisher::Publisher;
use oxy_platform::db::establish_connection;
use oxy_surface_core::agent_refusal::RefuseSandboxAgent;
use oxy_surface_core::audit::{self, AuditEntry, RequestActor};
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::dto::ApiErr;
use super::ops::{api_err, internal};
use crate::catalog_installs::{Ensured, ensure_install, refresh_store, sweep};
use oxy_access::staff::admin_scope::AdminScope;

pub const CATALOG_DEFAULT_SET: &str = "app.catalog_default_set";
pub const CATALOG_INSTALLED: &str = "app.catalog_installed";
pub const CATALOG_RETIRED: &str = "app.catalog_retired";

pub(super) fn routes() -> axum::Router<crate::CustomAppsState> {
    use axum::routing::{get, post, put};
    axum::Router::new()
        .route("/catalog", get(list_catalog))
        .route("/{id}/catalog/default", put(set_default))
        .route("/{id}/catalog/installs", post(install_into_org))
        .route(
            "/{id}/catalog/installs/{install_id}/refresh",
            post(refresh_install),
        )
        .route("/{id}/catalog/retire", post(retire))
}

/// One built-in app on the Catalog page.
#[derive(Debug, Serialize)]
pub struct CatalogEntry {
    pub app_id: Uuid,
    pub slug: String,
    pub name: String,
    pub publisher_org_slug: String,
    pub is_default: bool,
    /// The writer an operator provisions in an install's org:
    /// `app:cat__<id>`.
    pub writer: String,
    /// At most [`MAX_ORG_ROWS`], by org slug: an app installed into every org of a
    /// large deployment is otherwise one row per org in a single response.
    pub installs: Vec<InstallRow>,
    /// Installs in scope before the cap, so the page can say "500 of 2,400".
    pub installs_total: usize,
    /// For a default app, the orgs in scope that have no install, and why. At most
    /// [`MAX_ORG_ROWS`], by org slug.
    pub not_installed: Vec<OrgRef>,
    /// Orgs without an install before the cap.
    pub not_installed_total: usize,
}

/// The most org rows either list of one catalog entry carries.
///
/// A catalog app installs into orgs, and a default one into every org, so both lists
/// grow with the deployment rather than with the catalog. The cut is ordered (by org
/// slug, then id) so it falls in the same place twice, and stated by the totals beside
/// it — the airhouse fleet's shape (`MAX_FLEET_ROWS`).
pub const MAX_ORG_ROWS: usize = 500;

/// Cut a list to `cap` and report how long it was.
fn capped<T>(mut rows: Vec<T>, cap: usize) -> (Vec<T>, usize) {
    let total = rows.len();
    rows.truncate(cap);
    (rows, total)
}

/// One install and its store.
#[derive(Debug, Serialize)]
pub struct InstallRow {
    pub install_id: Uuid,
    pub org_id: Uuid,
    pub org_slug: String,
    pub slug: String,
    /// `ready`, `needs_store`, `failed`, or `unknown` for an install that
    /// predates the state it would be recorded in.
    pub store: String,
    pub pinned_build_id: Option<Uuid>,
    pub last_error: Option<String>,
}

/// An org with no install of a default app: `no_workspace`, `slug_taken`, or
/// `pending` (the next sweep installs it).
#[derive(Debug, Serialize)]
pub struct OrgRef {
    pub org_id: Uuid,
    pub org_slug: String,
    pub reason: &'static str,
}

#[derive(Debug, Deserialize)]
pub struct DefaultBody {
    pub default: bool,
}

#[derive(Debug, Deserialize)]
pub struct InstallBody {
    pub org_id: Uuid,
}

type Scope = Option<HashSet<Uuid>>;

/// The caller's reach, resolved once at the staff gate, as a set (`None` = every org).
fn scope_of(scope: &AdminScope) -> Scope {
    scope.orgs().map(|orgs| orgs.iter().copied().collect())
}

fn reaches(scope: &Scope, org_id: Uuid) -> bool {
    scope.as_ref().is_none_or(|orgs| orgs.contains(&org_id))
}

fn refuse_publish_token(marker: Option<&Extension<AppPublishTokenAuth>>) -> Result<(), ApiErr> {
    match marker {
        Some(_) => Err(api_err(
            StatusCode::FORBIDDEN,
            "a publish token cannot install apps into other orgs: sign in as a person",
        )),
        None => Ok(()),
    }
}

/// `GET /api/customer-apps/catalog`.
pub async fn list_catalog(scope: AdminScope) -> Result<Json<Vec<CatalogEntry>>, ApiErr> {
    let db = establish_connection().await.map_err(internal)?;
    let scope = scope_of(&scope);
    let listings = CatalogApps::find()
        .order_by_asc(catalog_apps::Column::AppId)
        .all(&db)
        .await
        .map_err(internal)?;
    let slugs = org_slugs(&db).await?;
    let mut entries = Vec::with_capacity(listings.len());
    for listing in listings {
        let Some(app) = Apps::find_by_id(listing.app_id)
            .one(&db)
            .await
            .map_err(internal)?
        else {
            continue;
        };
        entries.push(entry(&db, &scope, &slugs, &app, &listing).await?);
    }
    Ok(Json(entries))
}

async fn org_slugs(db: &DatabaseConnection) -> Result<HashMap<Uuid, String>, ApiErr> {
    Ok(Organizations::find()
        .all(db)
        .await
        .map_err(internal)?
        .into_iter()
        .map(|org| (org.id, org.slug))
        .collect())
}

async fn entry(
    db: &DatabaseConnection,
    scope: &Scope,
    slugs: &HashMap<Uuid, String>,
    app: &apps::Model,
    listing: &catalog_apps::Model,
) -> Result<CatalogEntry, ApiErr> {
    let installs: Vec<apps::Model> = oxy_custom_apps::catalog::installs_of(db, app.id)
        .await
        .map_err(internal)?
        .into_iter()
        .filter(|install| reaches(scope, install.org_id))
        .collect();
    let ids: Vec<Uuid> = installs.iter().map(|install| install.id).collect();
    let states = install_state::states_of(db, &ids).await.map_err(internal)?;
    let mut rows: Vec<InstallRow> = installs
        .iter()
        .map(|install| install_row(install, states.get(&install.id), slugs))
        .collect();
    rows.sort_by(|a, b| {
        a.org_slug
            .cmp(&b.org_slug)
            .then_with(|| a.install_id.cmp(&b.install_id))
    });
    let (rows, installs_total) = capped(rows, MAX_ORG_ROWS);
    let not_installed = if listing.is_default {
        not_installed(db, scope, slugs, app, &installs).await?
    } else {
        Vec::new()
    };
    let (not_installed, not_installed_total) = capped(not_installed, MAX_ORG_ROWS);
    Ok(CatalogEntry {
        app_id: app.id,
        slug: app.slug.clone(),
        name: app.name.clone(),
        publisher_org_slug: slugs.get(&app.org_id).cloned().unwrap_or_default(),
        is_default: listing.is_default,
        writer: format!(
            "app:{}",
            oxy_oltp::catalog_writer::catalog_writer_name(app.id)
        ),
        installs: rows,
        installs_total,
        not_installed,
        not_installed_total,
    })
}

fn install_row(
    install: &apps::Model,
    state: Option<&entity::catalog_install_state::Model>,
    slugs: &HashMap<Uuid, String>,
) -> InstallRow {
    InstallRow {
        install_id: install.id,
        org_id: install.org_id,
        org_slug: slugs.get(&install.org_id).cloned().unwrap_or_default(),
        slug: install.slug.clone(),
        store: state.map_or_else(|| "unknown".to_string(), |row| row.store.clone()),
        pinned_build_id: state.and_then(|row| row.pinned_build_id),
        last_error: state.and_then(|row| row.last_error.clone()),
    }
}

/// The orgs in scope a default app has not reached, and why.
async fn not_installed(
    db: &DatabaseConnection,
    scope: &Scope,
    slugs: &HashMap<Uuid, String>,
    app: &apps::Model,
    installs: &[apps::Model],
) -> Result<Vec<OrgRef>, ApiErr> {
    let installed: HashSet<Uuid> = installs.iter().map(|install| install.org_id).collect();
    let with_workspace: HashSet<Uuid> = sweep::orgs_with_a_workspace(db)
        .await
        .map_err(internal)?
        .into_iter()
        .collect();
    let taken = orgs_holding_both_slugs(db, &app.slug).await?;
    let mut missing: Vec<OrgRef> = slugs
        .iter()
        .filter(|(org_id, _)| {
            **org_id != app.org_id && !installed.contains(*org_id) && reaches(scope, **org_id)
        })
        .map(|(org_id, slug)| OrgRef {
            org_id: *org_id,
            org_slug: slug.clone(),
            reason: if !with_workspace.contains(org_id) {
                "no_workspace"
            } else if taken.contains(org_id) {
                "slug_taken"
            } else {
                "pending"
            },
        })
        .collect();
    missing.sort_by(|a, b| {
        a.org_slug
            .cmp(&b.org_slug)
            .then_with(|| a.org_id.cmp(&b.org_id))
    });
    Ok(missing)
}

/// Orgs whose own apps hold both `slug` and `<slug>-app`.
async fn orgs_holding_both_slugs(
    db: &DatabaseConnection,
    slug: &str,
) -> Result<HashSet<Uuid>, ApiErr> {
    let suffixed = format!("{slug}-app");
    let rows = Apps::find()
        .filter(apps::Column::Slug.is_in([slug.to_string(), suffixed]))
        .all(db)
        .await
        .map_err(internal)?;
    let mut count: HashMap<Uuid, u8> = HashMap::new();
    for row in rows {
        *count.entry(row.org_id).or_default() += 1;
    }
    Ok(count
        .into_iter()
        .filter_map(|(org, n)| (n >= 2).then_some(org))
        .collect())
}

/// The listed catalog app `id`, or the refusal.
async fn listed_app(
    db: &DatabaseConnection,
    id: Uuid,
) -> Result<(apps::Model, catalog_apps::Model), ApiErr> {
    let app = Apps::find_by_id(id)
        .one(db)
        .await
        .map_err(internal)?
        .ok_or_else(|| api_err(StatusCode::NOT_FOUND, "App not found."))?;
    let listing = CatalogApps::find_by_id(id)
        .one(db)
        .await
        .map_err(internal)?
        .ok_or_else(|| {
            api_err(
                StatusCode::CONFLICT,
                "This app is not listed in the catalog: list it first.",
            )
        })?;
    Ok((app, listing))
}

fn label(app: &apps::Model) -> String {
    format!("{} ({})", app.name, app.slug)
}

/// `PUT /api/customer-apps/{id}/catalog/default`.
pub async fn set_default(
    _: RefuseSandboxAgent,
    // One tuple extractor: who is asking and what they reach.
    (scope, actor): (AdminScope, RequestActor),
    marker: Option<Extension<AppPublishTokenAuth>>,
    Path(id): Path<Uuid>,
    Json(body): Json<DefaultBody>,
) -> Result<(StatusCode, Json<CatalogEntry>), ApiErr> {
    refuse_publish_token(marker.as_ref())?;
    let db = establish_connection().await.map_err(internal)?;
    let scope = scope_of(&scope);
    // A default app goes into every org, so only a grant that reaches every
    // org may make one. Turning it off touches no org's install.
    if body.default && scope.is_some() {
        return Err(api_err(
            StatusCode::FORBIDDEN,
            "A default app is installed into every org: only a grant that reaches every org \
             can make one. Install it into the orgs you reach instead.",
        ));
    }
    let (app, listing) = listed_app(&db, id).await?;
    let updated = catalog_apps::ActiveModel {
        app_id: ActiveValue::Unchanged(id),
        is_default: ActiveValue::Set(body.default),
        ..Default::default()
    }
    .update(&db)
    .await
    .map_err(internal)?;
    if listing.is_default != body.default {
        audit::record_best_effort(
            &db,
            AuditEntry::for_request(&actor, CATALOG_DEFAULT_SET)
                .org(app.org_id)
                .target("app", id.to_string(), label(&app))
                .change(
                    json!({ "default": listing.is_default }),
                    json!({ "default": body.default }),
                ),
        )
        .await;
    }
    // The installs are the fleet-claimed sweep's (`catalog_installs::sweep`),
    // within one interval: nothing is started from this request.
    let slugs = org_slugs(&db).await?;
    let entry = entry(&db, &scope, &slugs, &app, &updated).await?;
    Ok((StatusCode::ACCEPTED, Json(entry)))
}

/// `POST /api/customer-apps/{id}/catalog/installs`.
pub async fn install_into_org(
    (_, State(publisher)): (RefuseSandboxAgent, State<Publisher>),
    // One tuple extractor: who is asking and what they reach.
    (scope, actor): (AdminScope, RequestActor),
    marker: Option<Extension<AppPublishTokenAuth>>,
    Path(id): Path<Uuid>,
    Json(body): Json<InstallBody>,
) -> Result<Json<InstallRow>, ApiErr> {
    refuse_publish_token(marker.as_ref())?;
    let db = establish_connection().await.map_err(internal)?;
    let scope = scope_of(&scope);
    if !reaches(&scope, body.org_id) {
        return Err(api_err(
            StatusCode::FORBIDDEN,
            "Your grant does not reach that org.",
        ));
    }
    let (app, _) = listed_app(&db, id).await?;
    let install = match ensure_install((&db, &*publisher.oltp), &app, body.org_id)
        .await
        .map_err(internal)?
    {
        Ensured::Created(row) => {
            audit::record_best_effort(
                &db,
                AuditEntry::for_request(&actor, CATALOG_INSTALLED)
                    .org(body.org_id)
                    .target("app", row.id.to_string(), label(&row))
                    .change(json!({}), json!({ "catalog_app_id": id, "slug": row.slug })),
            )
            .await;
            row
        }
        Ensured::Existing(row) => row,
        Ensured::NoWorkspace => {
            return Err(api_err(
                StatusCode::CONFLICT,
                "That org has no workspace yet: it gets the app once it has one.",
            ));
        }
        Ensured::SlugTaken => {
            return Err(api_err(
                StatusCode::CONFLICT,
                format!(
                    "That org's own apps hold both {:?} and {:?}: rename one to install.",
                    app.slug,
                    format!("{}-app", app.slug)
                ),
            ));
        }
    };
    row_of(&db, &install).await.map(Json)
}

async fn row_of(db: &DatabaseConnection, install: &apps::Model) -> Result<InstallRow, ApiErr> {
    let state = install_state::state_of(db, install.id)
        .await
        .map_err(internal)?;
    let slugs: HashMap<Uuid, String> = Organizations::find_by_id(install.org_id)
        .one(db)
        .await
        .map_err(internal)?
        .map(|org| (org.id, org.slug))
        .into_iter()
        .collect();
    Ok(install_row(install, state.as_ref(), &slugs))
}

/// `POST /api/customer-apps/{id}/catalog/installs/{install_id}/refresh`.
pub async fn refresh_install(
    (_, State(publisher)): (RefuseSandboxAgent, State<Publisher>),
    scope: AdminScope,
    marker: Option<Extension<AppPublishTokenAuth>>,
    Path((id, install_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<InstallRow>, ApiErr> {
    refuse_publish_token(marker.as_ref())?;
    let db = establish_connection().await.map_err(internal)?;
    let scope = scope_of(&scope);
    let install = Apps::find_by_id(install_id)
        .one(&db)
        .await
        .map_err(internal)?
        .filter(|row| {
            row.source_config["catalog_app_id"] == json!(id) && reaches(&scope, row.org_id)
        })
        .ok_or_else(|| api_err(StatusCode::NOT_FOUND, "No such install of this app."))?;
    let state: StoreState = refresh_store((&db, &*publisher.oltp), &install)
        .await
        .map_err(internal)?;
    tracing::info!(install_id = %install.id, store = state.as_str(), "refreshed a catalog install's store");
    row_of(&db, &install).await.map(Json)
}

/// Refuse, before anything is removed, when an install cannot be deleted: its
/// org has a provisioned store for an app named like the install
/// (`ops::delete_one`'s own refusal), which deleting would orphan.
async fn refuse_undeletable(
    db: &DatabaseConnection,
    installs: &[apps::Model],
) -> Result<(), ApiErr> {
    for install in installs {
        let Some(writer) = oxy_oltp::schema::app_writer_name(&install.slug)
            .and_then(|name| oxy_oltp::schema::WriterRef::app(name).ok())
        else {
            continue;
        };
        if oxy_oltp::resolver::writer_is_provisioned(db, install.org_id, &writer)
            .await
            .map_err(internal)?
        {
            return Err(api_err(
                StatusCode::CONFLICT,
                format!(
                    "The install {:?} cannot be removed: its org has a store for {writer}, which \
                     deleting it would orphan. Nothing was removed.",
                    install.slug
                ),
            ));
        }
    }
    Ok(())
}

async fn clear_default(db: &DatabaseConnection, id: Uuid) -> Result<(), ApiErr> {
    catalog_apps::ActiveModel {
        app_id: ActiveValue::Unchanged(id),
        is_default: ActiveValue::Set(false),
        ..Default::default()
    }
    .update(db)
    .await
    .map(|_| ())
    .map_err(internal)
}

async fn record_retired(
    db: &DatabaseConnection,
    actor: &RequestActor,
    app: &apps::Model,
    installs: usize,
) {
    audit::record_best_effort(
        db,
        AuditEntry::for_request(actor, CATALOG_RETIRED)
            .org(app.org_id)
            .target("app", app.id.to_string(), label(app))
            .change(
                json!({ "listed": true, "installs": installs }),
                json!({ "listed": false, "installs": 0 }),
            ),
    )
    .await;
}

/// `POST /api/customer-apps/{id}/catalog/retire`.
pub async fn retire(
    _: RefuseSandboxAgent,
    scope: AdminScope,
    actor: RequestActor,
    marker: Option<Extension<AppPublishTokenAuth>>,
    // One extractor, so the handler stays within five arguments.
    (State(routes), State(queue), Path(id)): (
        State<std::sync::Arc<dyn oxy_custom_apps::custom_domains::DomainRoutes>>,
        State<crate::task_queue::TaskQueueHandle>,
        Path<Uuid>,
    ),
) -> Result<StatusCode, ApiErr> {
    refuse_publish_token(marker.as_ref())?;
    let db = establish_connection().await.map_err(internal)?;
    let scope = scope_of(&scope);
    let (app, _) = listed_app(&db, id).await?;
    let installs = oxy_custom_apps::catalog::installs_of(&db, id)
        .await
        .map_err(internal)?;
    if installs
        .iter()
        .any(|install| !reaches(&scope, install.org_id))
    {
        return Err(api_err(
            StatusCode::FORBIDDEN,
            "This app is installed in orgs your grant does not reach: nothing was removed.",
        ));
    }
    refuse_undeletable(&db, &installs).await?;
    // Not a default any more, before the first delete: the sweep must not put
    // back what this removes.
    clear_default(&db, id).await?;
    for install in &installs {
        super::ops::delete_one(&db, queue.as_ref(), install.id, routes.as_ref())
            .await
            .map_err(|e| api_err(e.status, e.message))?;
    }
    oxy_custom_apps::catalog::unlist(&db, id)
        .await
        .map_err(internal)?
        .map_err(super::catalog::catalog_refusal)?;
    // Unlisted, the app serves no install; drop what the cache still holds.
    oxy_custom_apps::cache::invalidate_app_resolution_cache_for_app(id);
    record_retired(&db, &actor, &app, installs.len()).await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod cap_tests {
    use super::*;

    #[test]
    fn a_capped_list_keeps_its_head_and_reports_its_length() {
        assert_eq!(capped(vec![1, 2, 3], 2), (vec![1, 2], 3));
        assert_eq!(capped(vec![1], 2), (vec![1], 1));
    }
}
