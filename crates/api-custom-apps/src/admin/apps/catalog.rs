//! `/api/customer-apps/{id}/catalog` — whether an app is offered for other
//! orgs to install, and its installs (`oxy_custom_apps::catalog`,
//! `internal-docs/catalog-apps.md`).
//!
//! - `GET` — the listing, and the installs this grant's scope reaches.
//! - `PUT` — list the app. Idempotent; a new listing writes one audit row,
//!   `app.catalog_listed`.
//! - `DELETE` — unlist it. Refused (`409`) while it has
//!   installs, which would stop being served; a removal writes
//!   `app.catalog_unlisted`.
//!
//! Guarded like the app's other settings: the console nest's layers
//! (owner-or-app-admin, `Action::PlatformApps`, the grant's app scope over
//! `{id}`), and here a sandbox agent token ([`RefuseSandboxAgent`]) and a
//! publish token are refused. Listing an app is a decision to serve its code
//! into other orgs, which no CI credential makes.
//!
//! Installs are created with `POST /api/customer-apps` and
//! `source: {"type": "catalog", "catalog_app_id": …}`, where the grant must
//! reach both orgs (`handlers::create_app`).

use axum::extract::Path;
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, FixedOffset};
use entity::prelude::{Apps, Organizations};
use oxy::database::client::establish_connection;
use oxy_app_core::agent_refusal::RefuseSandboxAgent;
use oxy_app_core::audit::{self, AuditEntry, RequestActor};
use oxy_auth::types::AppPublishTokenAuth;
use oxy_custom_apps::catalog::{self, CatalogRefusal, Listed};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use super::dto::ApiErr;
use super::handlers::scope_org_filter_checked;
use super::ops::{api_err, internal};

/// `/{id}/catalog`, merged into the console tree under its guard stack.
pub(super) fn routes() -> axum::Router<oxy_app_core::AppState> {
    axum::Router::new().route(
        "/{id}/catalog",
        axum::routing::get(get_catalog)
            .put(list_app)
            .delete(unlist_app),
    )
}

/// The audit action of a new listing.
pub const CATALOG_LISTED: &str = "app.catalog_listed";
/// The audit action of an unlisting.
pub const CATALOG_UNLISTED: &str = "app.catalog_unlisted";

/// An app's place in the catalog.
#[derive(Debug, Serialize)]
pub struct CatalogResponse {
    pub app_id: Uuid,
    pub listed: bool,
    pub listed_at: Option<DateTime<FixedOffset>>,
    pub listed_by: Option<Uuid>,
    /// The installs in orgs this grant reaches, oldest first.
    pub installs: Vec<InstallSummary>,
}

/// One install of a catalog app.
#[derive(Debug, Serialize)]
pub struct InstallSummary {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_slug: String,
    pub slug: String,
    pub name: String,
    pub project_id: Uuid,
    /// Whether the install serves production to its org's members
    /// (`published_at`), as for any app.
    pub published: bool,
}

/// The answer to a [`CatalogRefusal`]; what the operator does next is in its
/// message.
pub(super) fn catalog_refusal(refusal: CatalogRefusal) -> ApiErr {
    let status = match &refusal {
        CatalogRefusal::NotFound(_) => StatusCode::NOT_FOUND,
        CatalogRefusal::NotListed(_)
        | CatalogRefusal::IsInstall(_)
        | CatalogRefusal::HasInstalls { .. } => StatusCode::CONFLICT,
    };
    api_err(status, refusal.to_string())
}

/// `GET /api/customer-apps/{id}/catalog`.
pub async fn get_catalog(
    actor: RequestActor,
    Path(id): Path<Uuid>,
) -> Result<Json<CatalogResponse>, ApiErr> {
    let db = establish_connection().await.map_err(internal)?;
    app_or_404(&db, id).await?;
    Ok(Json(response(&db, &actor, id).await?))
}

/// `PUT /api/customer-apps/{id}/catalog`: list the app for install.
pub async fn list_app(
    _: RefuseSandboxAgent,
    actor: RequestActor,
    marker: Option<Extension<AppPublishTokenAuth>>,
    Path(id): Path<Uuid>,
) -> Result<Json<CatalogResponse>, ApiErr> {
    refuse_publish_token(marker.as_ref())?;
    let db = establish_connection().await.map_err(internal)?;
    let app = app_or_404(&db, id).await?;
    let listed = catalog::list(&db, &app, Some(actor.user.id))
        .await
        .map_err(internal)?
        .map_err(catalog_refusal)?;
    if let Listed::Listed(row) = &listed {
        audit::record_best_effort(
            &db,
            AuditEntry::for_request(&actor, CATALOG_LISTED)
                .org(app.org_id)
                .target("app", id.to_string(), label(&app))
                .change(
                    json!({ "listed": false }),
                    json!({ "listed": true, "listed_at": row.listed_at }),
                ),
        )
        .await;
    }
    Ok(Json(response(&db, &actor, id).await?))
}

/// `DELETE /api/customer-apps/{id}/catalog`: unlist the app.
pub async fn unlist_app(
    _: RefuseSandboxAgent,
    actor: RequestActor,
    marker: Option<Extension<AppPublishTokenAuth>>,
    Path(id): Path<Uuid>,
) -> Result<Json<CatalogResponse>, ApiErr> {
    refuse_publish_token(marker.as_ref())?;
    let db = establish_connection().await.map_err(internal)?;
    let app = app_or_404(&db, id).await?;
    let removed = catalog::unlist(&db, id)
        .await
        .map_err(internal)?
        .map_err(catalog_refusal)?;
    if let Some(row) = removed {
        audit::record_best_effort(
            &db,
            AuditEntry::for_request(&actor, CATALOG_UNLISTED)
                .org(app.org_id)
                .target("app", id.to_string(), label(&app))
                .change(
                    json!({ "listed": true, "listed_at": row.listed_at }),
                    json!({ "listed": false }),
                ),
        )
        .await;
    }
    Ok(Json(response(&db, &actor, id).await?))
}

fn refuse_publish_token(marker: Option<&Extension<AppPublishTokenAuth>>) -> Result<(), ApiErr> {
    if marker.is_some() {
        return Err(api_err(
            StatusCode::FORBIDDEN,
            "a publish token cannot change whether this app is offered to other orgs: sign in as a person",
        ));
    }
    Ok(())
}

async fn app_or_404(db: &DatabaseConnection, id: Uuid) -> Result<entity::apps::Model, ApiErr> {
    Apps::find_by_id(id)
        .one(db)
        .await
        .map_err(internal)?
        .ok_or_else(|| api_err(StatusCode::NOT_FOUND, "App not found."))
}

fn label(app: &entity::apps::Model) -> String {
    format!("{} ({})", app.name, app.slug)
}

/// The listing and the installs. `app_scope_guard` checked `{id}`; the
/// installs live in other orgs, so they are filtered by the grant's scope here,
/// failing closed on an unreadable grant as every targeted read does.
async fn response(
    db: &DatabaseConnection,
    actor: &RequestActor,
    id: Uuid,
) -> Result<CatalogResponse, ApiErr> {
    let listing = catalog::listing(db, id).await.map_err(internal)?;
    let scope = scope_org_filter_checked(db, &actor.user)
        .await
        .map_err(|e| {
            tracing::error!(target: "authz", error = %e, "platform grant unreadable on a catalog read");
            api_err(StatusCode::INTERNAL_SERVER_ERROR, "Could not verify grant scope.")
        })?;
    let installs: Vec<entity::apps::Model> = catalog::installs_of(db, id)
        .await
        .map_err(internal)?
        .into_iter()
        .filter(|app| scope.as_ref().is_none_or(|orgs| orgs.contains(&app.org_id)))
        .collect();
    let org_ids: Vec<Uuid> = installs.iter().map(|app| app.org_id).collect();
    let org_slugs: std::collections::HashMap<Uuid, String> = if org_ids.is_empty() {
        Default::default()
    } else {
        Organizations::find()
            .filter(entity::organizations::Column::Id.is_in(org_ids))
            .all(db)
            .await
            .map_err(internal)?
            .into_iter()
            .map(|org| (org.id, org.slug))
            .collect()
    };
    Ok(CatalogResponse {
        app_id: id,
        listed: listing.is_some(),
        listed_at: listing.as_ref().map(|row| row.listed_at),
        listed_by: listing.and_then(|row| row.listed_by),
        installs: installs
            .into_iter()
            .map(|app| InstallSummary {
                id: app.id,
                org_slug: org_slugs.get(&app.org_id).cloned().unwrap_or_default(),
                org_id: app.org_id,
                slug: app.slug,
                name: app.name,
                project_id: app.project_id,
                published: app.published_at.is_some(),
            })
            .collect(),
    })
}

/// An install's store migrated before the org can use it
/// (`custom_apps_migrations::install`). The store itself is an operator's to
/// provision; when the org has none, or a migration fails, the new row is
/// rolled back, as a failed scaffold is, and the answer says what to do: an
/// install whose functions would find no tables is not one to keep. Any other
/// new row passes through.
pub(super) async fn set_up_install_store(
    db: &DatabaseConnection,
    created: Json<super::dto::AppResponse>,
) -> Result<Json<super::dto::AppResponse>, ApiErr> {
    if created.source_type != oxy_custom_apps::source::CATALOG_SOURCE_TYPE {
        return Ok(created);
    }
    let row = Apps::find_by_id(created.id)
        .one(db)
        .await
        .map_err(internal)?
        .ok_or_else(|| api_err(StatusCode::NOT_FOUND, "App not found."))?;
    let Err(e) = crate::custom_apps_migrations::migrate_new_install(db, &row).await else {
        return Ok(created);
    };
    tracing::warn!(app_id = %row.id, error = %e, "install store not ready; rolling back app row");
    let _ = Apps::delete_by_id(row.id).exec(db).await;
    crate::custom_apps_cache::invalidate_app_resolution_cache();
    Err(api_err(
        StatusCode::CONFLICT,
        format!("The install's store is not ready: {e}"),
    ))
}
