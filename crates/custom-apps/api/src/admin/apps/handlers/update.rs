//! `PATCH /admin/apps/{id}`: rename, move, re-source.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use chrono::Utc;
use entity::apps;
use entity::prelude::{Apps, Organizations};
use oxy_access::staff::admin_scope::AdminScope;
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_platform::db::establish_connection;
use sea_orm::{ActiveModelTrait, ActiveValue, EntityTrait, TransactionTrait};
use uuid::Uuid;

use crate::admin::apps::dto::*;
use crate::admin::apps::ops::*;
use crate::custom_apps_source::SourceSpec;

use oxy_custom_apps::app_names::{is_valid_slug, validate_display_name};
use oxy_custom_apps::custom_domains::DomainRoutes;
use oxy_custom_apps::custom_domains::session::{Revoked, revoke_for_app, revoke_reason};
// `pub`: the extracted `oxy-api-partner-console` surface publishes/unpublishes a
// client's app through these.
// `pub`, beside `publish_one`: whoever calls it says who records the audit row.

/// The error the rename guard returns when an app has a provisioned OLTP store.
/// Carries a body (via [`ApiErr`]) so the operator sees the actual instruction —
/// a bare 409 is indistinguishable from "slug already taken", and the action it
/// needs (per-writer deprovision) lives in another console. Shares its prose with
/// the delete guard via [`oltp_store_blocks_message`] so the two can't drift.
fn oltp_store_blocks(action: &str, org_id: Uuid, writer: &oxy_oltp::schema::WriterRef) -> ApiErr {
    api_err(
        StatusCode::CONFLICT,
        oltp_store_blocks_message(action, org_id, writer),
    )
}

/// The app `id`, when this grant's scope reaches its org. Status-aware, so a
/// 500 (unreadable grant) doesn't read as "App not found."; the 404 IS the
/// intended scope-hiding answer for out-of-scope.
async fn app_in_scope(
    scope: &AdminScope,
    db: &sea_orm::DatabaseConnection,
    id: Uuid,
) -> Result<apps::Model, ApiErr> {
    let existing = Apps::find_by_id(id)
        .one(db)
        .await
        .map_err(internal)?
        .ok_or_else(|| api_err(StatusCode::NOT_FOUND, "App not found."))?;
    scope.require(existing.org_id).map_err(|s| {
        let msg = if s == StatusCode::NOT_FOUND {
            "App not found."
        } else {
            "Could not verify access to this app."
        };
        api_err(s, msg)
    })?;
    Ok(existing)
}

/// The `(source_type, source_config)` a `PATCH` writes, refusing a change to
/// or from a catalog install: an install is made by `create_app` and stays
/// one, because turning an app with builds and data into an install, or an
/// install into an empty app, is a delete and a create, each with its own
/// checks.
fn source_columns(
    existing: &apps::ActiveModel,
    source: SourceSpec,
) -> Result<(String, serde_json::Value), ApiErr> {
    let is_install = existing
        .source_type
        .try_as_ref()
        .is_some_and(|t| t == oxy_custom_apps::source::CATALOG_SOURCE_TYPE);
    if matches!(source, SourceSpec::Catalog { .. }) || is_install {
        return Err(api_err(
            StatusCode::BAD_REQUEST,
            "An app's source cannot change to or from a catalog install. \
             Create the install with POST /api/customer-apps instead.",
        ));
    }
    Ok(source.into_columns())
}

pub async fn update_app(
    _: oxy_surface_core::agent_refusal::RefuseSandboxAgent,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    scope: AdminScope,
    // One extractor, so the handler stays within five arguments.
    (State(routes), Path(id)): (State<std::sync::Arc<dyn DomainRoutes>>, Path<Uuid>),
    Json(req): Json<UpdateAppRequest>,
) -> Result<Json<AppResponse>, ApiErr> {
    let db = establish_connection().await.map_err(internal)?;
    let existing = app_in_scope(&scope, &db, id).await?;
    let org_id = existing.org_id;

    if let Some(slug) = req.slug.as_deref() {
        check_slug_change(&db, &existing, slug.trim()).await?;
    }

    // A move must stay inside the app's own org: the bundle runs against whatever
    // workspace this row names. Only an actual move is checked, so re-sending the
    // current `project_id` still saves the rest of the edit — including for an app
    // whose workspace has since been deleted.
    let moves_workspace = req.project_id.is_some_and(|pid| pid != existing.project_id);
    if let Some(pid) = req.project_id
        && moves_workspace
    {
        ensure_workspace_in_org(&db, pid, org_id).await?;
    }

    let mut active: apps::ActiveModel = existing.into();
    apply_edits(&mut active, req)?;
    let updated = save_update(&db, active, (id, user.id), moves_workspace, routes.as_ref()).await?;

    // This handler can change the **slug**, which is the serve path's cache
    // KEY, as well as source/branch/project. Without this the old slug keeps
    // resolving (and the new one 404s) until the TTL expires.
    crate::custom_apps_cache::invalidate_app_resolution_cache();
    // The others find the entry by the app's id, so the old slug goes there too.
    crate::custom_apps_cache::announce_app_changed(id);
    // A custom domain's cached answer names the app by its slug.
    oxy_host_dispatch::custom_domain_host::invalidate_all();

    let org = Organizations::find_by_id(org_id)
        .one(&db)
        .await
        .map_err(internal)?
        .ok_or_else(|| api_err(StatusCode::INTERNAL_SERVER_ERROR, "Organization not found."))?;
    Ok(Json(AppResponse::from_model_with_org(updated, &org.slug)))
}

/// The slug rule for a `PATCH` naming `slug` (already trimmed): well-formed, not
/// taken in the org, and not a rename that strands a provisioned OLTP store.
async fn check_slug_change(
    db: &sea_orm::DatabaseConnection,
    existing: &apps::Model,
    slug: &str,
) -> Result<(), ApiErr> {
    let (id, org_id) = (existing.id, existing.org_id);
    if !is_valid_slug(slug) {
        return Err(api_err(
            StatusCode::BAD_REQUEST,
            "Invalid slug: use 1–63 lowercase letters, digits, or hyphens.",
        ));
    }
    if slug != existing.slug && slug_taken_in_org(db, org_id, slug).await? {
        return Err(api_err(
            StatusCode::CONFLICT,
            "A different app in this org already uses that slug.",
        ));
    }
    // Refuse a rename that would strand a provisioned OLTP store. `ctx.oltp`
    // derives its writer from the app's slug (`app_writer_name`), so changing
    // the slug would (a) orphan the existing `app_<oldslug>` schema — its rows
    // become unreachable — and (b) free the old slug for another app to claim,
    // which would then resolve the SAME schema: the cross-app reach the
    // derivation exists to prevent, reopened by two ordinary admin edits. The
    // store must be deprovisioned before the app can be renamed. Checked
    // whatever the tenant's status, since the schema exists either way. This
    // 409 shares its status with the slug-taken one above but carries a
    // distinct body, so the operator gets the deprovision instruction rather
    // than concluding the slug is taken.
    if slug != existing.slug
        && let Some(writer) = oxy_oltp::schema::app_writer_name(&existing.slug)
            .and_then(|w| oxy_oltp::schema::WriterRef::app(w).ok())
        && oxy_oltp::resolver::writer_is_provisioned(db, org_id, &writer)
            .await
            .map_err(internal)?
    {
        tracing::warn!(
            app_id = %id, org_id = %org_id, old_slug = %existing.slug, new_slug = %slug,
            "refused app rename: a provisioned OLTP store would be orphaned and its slug freed"
        );
        return Err(oltp_store_blocks("renamed", org_id, &writer));
    }
    Ok(())
}

/// Fold the request's edits into `active`, field by field.
fn apply_edits(active: &mut apps::ActiveModel, req: UpdateAppRequest) -> Result<(), ApiErr> {
    if let Some(n) = req.name {
        validate_display_name(&n).map_err(|msg| api_err(StatusCode::BAD_REQUEST, msg))?;
        active.name = ActiveValue::Set(n);
    }
    if let Some(s) = req.slug {
        active.slug = ActiveValue::Set(s.trim().to_string());
    }
    if let Some(pid) = req.project_id {
        active.project_id = ActiveValue::Set(pid);
    }
    if let Some(b) = req.branch {
        active.branch = ActiveValue::Set(b);
    }
    if let Some(s) = req.status {
        active.status = ActiveValue::Set(s);
    }
    if let Some(source) = req.source {
        let (source_type, source_config) = source_columns(active, source)?;
        active.source_type = ActiveValue::Set(source_type);
        active.source_config = ActiveValue::Set(source_config);
    }
    active.updated_at = ActiveValue::Set(Utc::now().fixed_offset());
    Ok(())
}

/// Write `active` in one transaction, ending the custom-domain sessions of an
/// app whose workspace moved; `(id, actor_id)` is the app and who edits it, and
/// `routes` forgets the domains' cached routing after the commit.
async fn save_update(
    db: &sea_orm::DatabaseConnection,
    active: apps::ActiveModel,
    (id, actor_id): (Uuid, Uuid),
    moves_workspace: bool,
    routes: &dyn DomainRoutes,
) -> Result<apps::Model, ApiErr> {
    let txn = db.begin().await.map_err(internal)?;
    let updated = active.update(&txn).await.map_err(|e| {
        if oxy_platform::db::is_unique_violation(&e) {
            return api_err(
                StatusCode::CONFLICT,
                "A different app in this org already uses that slug.",
            );
        }
        tracing::error!("Failed to update app {id}: {e}");
        internal(e)
    })?;
    // A session opened on one of the app's custom domains carries a grant on
    // the workspace it was opened for; after a move that grant reaches nothing,
    // so end those sessions and let the next visit open one on the new one.
    // In the move's transaction: a failed revoke fails the move, which can be
    // retried, rather than leaving twelve-hour sessions that reach nothing.
    let sessions = &crate::custom_domains_admin::sessions::OxyAuthDomainSessions;
    let revoked = if moves_workspace {
        revoke_for_app(
            &txn,
            sessions,
            id,
            (Some(actor_id), revoke_reason::APP_MOVED),
        )
        .await
        .map_err(|e| {
            tracing::error!("update_app {id}: custom-domain sessions not revoked: {e}");
            internal(e)
        })?
    } else {
        Revoked::default()
    };
    txn.commit().await.map_err(internal)?;
    // The caches forget only now: forgetting before the commit would let a
    // request in between re-cache a token that is still live.
    revoked.forget(sessions, routes);
    if moves_workspace {
        sweep_after_move(db, (id, actor_id), routes).await;
    }
    Ok(updated)
}

/// Once more after the commit: a sign-in that read the old workspace and
/// minted while the move was in flight committed a token the sweep in the
/// transaction could not see. Best effort — the move itself has landed.
async fn sweep_after_move(
    db: &sea_orm::DatabaseConnection,
    (id, actor_id): (Uuid, Uuid),
    routes: &dyn DomainRoutes,
) {
    let sessions = &crate::custom_domains_admin::sessions::OxyAuthDomainSessions;
    match revoke_for_app(db, sessions, id, (Some(actor_id), revoke_reason::APP_MOVED)).await {
        Ok(late) => late.forget(sessions, routes),
        Err(e) => tracing::warn!("update_app {id}: post-move domain sweep failed: {e}"),
    }
}
