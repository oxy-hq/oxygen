//! `POST /admin/apps`: registration, with the body's org checked against the caller's scope.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use chrono::Utc;
use entity::apps;
use entity::prelude::{Apps, Organizations};
use oxy_access::staff::admin_scope::AdminScope;
use oxy_platform::db::establish_connection;
use sea_orm::{ActiveModelTrait, ActiveValue, EntityTrait, ModelTrait};
use uuid::Uuid;

use crate::admin::apps::catalog::catalog_refusal;
use crate::admin::apps::dto::*;
use crate::admin::apps::ops::*;
use crate::custom_apps_source::SourceSpec;

use crate::admin::apps::dto::CreateAppRequest;
use oxy_custom_apps::app_names::{is_valid_slug, validate_display_name};
// `pub`: the extracted `oxy-api-partner-console` surface publishes/unpublishes a
// client's app through these.
// `pub`, beside `publish_one`: whoever calls it says who records the audit row.

pub async fn create_app(
    (_, State(publisher)): (
        oxy_surface_core::agent_refusal::RefuseSandboxAgent,
        State<oxy_custom_apps::publisher::Publisher>,
    ),
    scope: AdminScope,
    Json(req): Json<CreateAppRequest>,
) -> Result<Json<AppResponse>, ApiErr> {
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("DB connection error: {e}");
        internal(e)
    })?;

    // Scope exception #1 (see `app_scope_guard`): the target org arrives in the BODY, so
    // the path-based guard can't see it. Without this a grant bounded to org A could
    // register an app in org B and then reach it legitimately ever after — scope would
    // be bypassable by creating your way in.
    scope
        .require(req.org_id)
        .map_err(|s| api_err(s, "Organization not found."))?;
    // An install serves another app's builds, so the grant must reach that
    // app's org too: otherwise a grant bounded to org A could serve org B's
    // app into A. Answered as the app not existing, as scope hides it.
    if let SourceSpec::Catalog { catalog_app_id } = &req.source {
        let target = Apps::find_by_id(*catalog_app_id)
            .one(&db)
            .await
            .map_err(internal)?;
        let missing = || {
            api_err(
                StatusCode::NOT_FOUND,
                format!("Catalog app {catalog_app_id} not found."),
            )
        };
        let target = target.ok_or_else(missing)?;
        scope.require(target.org_id).map_err(|s| {
            if s == StatusCode::NOT_FOUND {
                missing()
            } else {
                api_err(s, "Could not verify access to the catalog app.")
            }
        })?;
    }

    let created = create_app_unscoped(Json(req)).await?;
    crate::admin::apps::catalog::set_up_install_store((&db, &*publisher.oltp), created).await
}

/// The workspace a new row names belongs to its org; and an install
/// (`oxy_custom_apps::catalog`) names a listed app and asks for no scaffold.
async fn ensure_valid_target(
    db: &sea_orm::DatabaseConnection,
    req: &CreateAppRequest,
) -> Result<(), ApiErr> {
    ensure_workspace_in_org(db, req.project_id, req.org_id).await?;
    refuse_bad_install(db, req).await
}

/// An install (`oxy_custom_apps::catalog`) serves a listed app's builds and
/// has no source of its own to scaffold. Nothing to check for any other
/// source.
async fn refuse_bad_install(
    db: &sea_orm::DatabaseConnection,
    req: &CreateAppRequest,
) -> Result<(), ApiErr> {
    let SourceSpec::Catalog { catalog_app_id } = &req.source else {
        return Ok(());
    };
    if req.scaffold_pr || req.template_id.is_some() {
        return Err(api_err(
            StatusCode::BAD_REQUEST,
            "An install of a catalog app serves that app's builds: it takes no \
             scaffold PR and no template.",
        ));
    }
    oxy_custom_apps::catalog::install_target(db, *catalog_app_id)
        .await
        .map_err(internal)?
        .map_err(catalog_refusal)?;
    Ok(())
}

/// Registration, once [`create_app`] has checked scope. Private so the handler
/// is the only way in — it was `pub` for the removed `oxy apps create`, which made
/// it a second, unchecked door.
async fn create_app_unscoped(
    Json(req): Json<CreateAppRequest>,
) -> Result<Json<AppResponse>, ApiErr> {
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("DB connection error: {e}");
        internal(e)
    })?;

    // Validate the template_id up-front before any side effects so we
    // return 400 immediately for unknown ids without touching the DB.
    let template_id = validate_template_id(req.template_id.as_deref())
        .map_err(|msg| api_err(StatusCode::BAD_REQUEST, msg))?
        .to_string();

    // Validate the display name: rejects chars that would break the
    // scaffolded JSON / JSX so a poisonous name can't produce a
    // bundle that fails the probe (or worse) after we open the PR.
    validate_display_name(&req.name).map_err(|msg| api_err(StatusCode::BAD_REQUEST, msg))?;

    // Resolve org first — we need org.slug for the URL we return.
    let org = Organizations::find_by_id(req.org_id)
        .one(&db)
        .await
        .map_err(|e| {
            tracing::error!("Failed to look up org {}: {e}", req.org_id);
            internal(e)
        })?
        .ok_or_else(|| {
            api_err(
                StatusCode::NOT_FOUND,
                format!("Organization {} not found.", req.org_id),
            )
        })?;

    // The workspace must belong to the org the row is created in: the bundle runs
    // against whatever workspace `project_id` names. Same rule `update_app` holds a
    // move to, checked with the rest of the validation so a refusal inserts no row
    // and opens no scaffold PR.
    ensure_valid_target(&db, &req).await?;

    let slug = resolve_slug(&db, &req, &org).await?;
    let scaffold_pr = req.scaffold_pr;
    let model = new_app_model(req, slug, &org.slug);
    let row = insert_app(&db, model).await?;
    let row = if scaffold_pr {
        scaffold_or_roll_back(&db, row, &org, template_id).await?
    } else {
        row
    };
    Ok(Json(AppResponse::from_model_with_org(row, &org.slug)))
}

/// Slug: caller-supplied wins, but we still validate + collision-check.
/// No caller slug? Auto-derive from name and dedupe with `-2`, `-3`, …
/// until unique within this org.
async fn resolve_slug(
    db: &sea_orm::DatabaseConnection,
    req: &CreateAppRequest,
    org: &entity::organizations::Model,
) -> Result<String, ApiErr> {
    let Some(s) = req.slug.as_deref() else {
        return unique_slug_for_name(db, req.org_id, &req.name).await;
    };
    let s = s.trim();
    if !is_valid_slug(s) {
        return Err(api_err(
            StatusCode::BAD_REQUEST,
            format!(
                "Slug {s:?} isn't valid. Use lowercase letters, digits, and \
                 single hyphens; 1–63 chars; no leading/trailing/double hyphens."
            ),
        ));
    }
    if slug_taken_in_org(db, req.org_id, s).await? {
        return Err(api_err(
            StatusCode::CONFLICT,
            format!(
                "An app with slug {s:?} already exists in org {:?}. \
                 The slug is locked to the bundle's baked OXY_APP_BASE_PATH, \
                 so the existing app needs to be deleted (or renamed) before \
                 you can link this bundle.",
                org.slug
            ),
        ));
    }
    Ok(s.to_string())
}

/// The row a registration inserts.
fn new_app_model(req: CreateAppRequest, slug: String, org_slug: &str) -> apps::ActiveModel {
    let now = Utc::now().fixed_offset();
    let (source_type, source_config) = req.source.into_columns();

    // `repo_path` is the stable cross-env identifier for the bundle.
    // Operator-overridable; defaults to the row's `<org_slug>/<slug>` pair
    // so the common case (admin row name matches the repo path) requires no
    // extra input.
    let repo_path = req
        .repo_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_matches('/').to_string())
        .unwrap_or_else(|| format!("{org_slug}/{slug}"));

    apps::ActiveModel {
        // Leave to the DB default ('org'): a new app is org-visible unless
        // explicitly restricted later.
        visibility: sea_orm::ActiveValue::NotSet,
        require_second_person_to_promote: sea_orm::ActiveValue::NotSet,
        promotion_checks: sea_orm::ActiveValue::NotSet,
        llm_paused: sea_orm::ActiveValue::NotSet,
        functions_paused: sea_orm::ActiveValue::NotSet,
        function_pauses: sea_orm::ActiveValue::NotSet,
        id: ActiveValue::Set(Uuid::new_v4()),
        slug: ActiveValue::Set(slug),
        name: ActiveValue::Set(req.name),
        org_id: ActiveValue::Set(req.org_id),
        project_id: ActiveValue::Set(req.project_id),
        branch: ActiveValue::Set(req.branch),
        source_repo: ActiveValue::Set("oxy-hq/customer-apps".to_string()),
        status: ActiveValue::Set("created".to_string()),
        source_type: ActiveValue::Set(source_type),
        source_config: ActiveValue::Set(source_config),
        bootstrap_pr_url: ActiveValue::NotSet,
        last_synced_at: ActiveValue::NotSet,
        // No per-deployment override on create — defaults to "use the
        // bundle's bundled oxy-app.json."
        manifest_override: ActiveValue::NotSet,
        // A new app is a draft until its first build is promoted.
        published_at: ActiveValue::NotSet,
        repo_path: ActiveValue::Set(Some(repo_path)),
        last_promoted_by: ActiveValue::NotSet,
        last_promoted_at: ActiveValue::NotSet,
        created_at: ActiveValue::Set(now),
        updated_at: ActiveValue::Set(now),
    }
}

async fn insert_app(
    db: &sea_orm::DatabaseConnection,
    model: apps::ActiveModel,
) -> Result<apps::Model, ApiErr> {
    model.insert(db).await.map_err(|e| {
        // Defensive 409 — the in-process dedup above should have caught any
        // collision, but a race between two concurrent admins could still
        // hit the unique index.
        if oxy_platform::db::is_unique_violation(&e) {
            return api_err(
                StatusCode::CONFLICT,
                "Another admin just created an app with this slug. Retry.",
            );
        }
        tracing::error!("Failed to insert app: {e}");
        internal(e)
    })
}

/// The caller asked for a scaffold PR: open one synchronously. Failure rolls the
/// row back so we never persist an app whose caller asked for a PR and didn't
/// get one — the only state that exists post-handler is the state the response
/// reflects.
async fn scaffold_or_roll_back(
    db: &sea_orm::DatabaseConnection,
    row: apps::Model,
    org: &entity::organizations::Model,
    template_id: String,
) -> Result<apps::Model, ApiErr> {
    match crate::custom_apps_scaffold::scaffold_pr(db, &row, org, &template_id).await {
        Ok(pr_url) => {
            let active = apps::ActiveModel {
                id: ActiveValue::Unchanged(row.id),
                bootstrap_pr_url: ActiveValue::Set(Some(pr_url)),
                updated_at: ActiveValue::Set(Utc::now().fixed_offset()),
                ..Default::default()
            };
            active.update(db).await.map_err(|e| {
                tracing::error!("Failed to persist bootstrap_pr_url: {e}");
                internal(e)
            })
        }
        Err(err) => {
            tracing::error!(
                "PR scaffold failed for {}: {err}; rolling back app row",
                row.id
            );
            let _ = row.clone().delete(db).await;
            // A request during the scaffold call may have cached this row; the
            // serve path must not keep answering from a row that is gone.
            crate::custom_apps_cache::invalidate_app_resolution_cache();
            Err(api_err(
                StatusCode::BAD_GATEWAY,
                format!("Couldn't open scaffold PR: {err}"),
            ))
        }
    }
}
