//! Publish, unpublish and rollback: the moves of an app's production pointer.
//! Each reaches the publish saga through the console port
//! (`oxy_surface_core::app_lifecycle::AppLifecycle`, custom-apps split C10a),
//! which fixes who records the audit row as these handlers always did: the
//! handler, after the move.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use entity::apps;
use entity::prelude::{AppBuilds, Apps};
use oxy_platform::db::establish_connection;
use oxy_surface_core::app_lifecycle::{AppLifecycle, ConsoleChecks, PromoteRefusal};
use sea_orm::EntityTrait;
use uuid::Uuid;

use crate::admin::apps::dto::*;
use crate::admin::apps::ops::*;

/// Publish: point the published channel at the current draft build (see
/// [`publish_one`]) and stamp `published_at = now()` so the customer-facing
/// auth gate flips and the workspace sidebar picks up the entry.
///
/// The body is optional: `{"override_checks": {"reason": "…"}}` makes the draft
/// live past the promote checks gate (`custom_apps_promote::checks_override`).
pub async fn publish_app(
    // The saga's side of the move, the console port (custom-apps split C10a).
    (_, State(lifecycle)): (
        oxy_surface_core::agent_refusal::RefuseSandboxAgent,
        State<Arc<dyn AppLifecycle>>,
    ),
    user: oxy_surface_core::audit::RequestActor,
    marker: Option<axum::Extension<oxy_authn::types::AppPublishTokenAuth>>,
    Path(id): Path<Uuid>,
    body: axum::body::Bytes,
) -> Result<Json<PromoteResponse>, PromoteRefusal> {
    let asked = MakeLiveRequest::of(&body).map_err(|message| PromoteRefusal::Coded {
        status: StatusCode::BAD_REQUEST,
        code: "invalid_body",
        message,
    })?;
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("publish_app DB connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let checks = ConsoleChecks {
        override_reason: asked.override_checks.as_ref().map(|o| o.reason.as_str()),
        publish_token: marker.is_some(),
    };
    // A bare status, as always — but for a draft a sandbox agent token
    // published, which is `409 draft_published_by_agent` with who and what to do.
    let updated = lifecycle.make_live(&db, id, &user, checks).await?;
    crate::custom_apps_auth::invalidate_access_cache();
    let org = load_org(&db, updated.org_id).await?;

    // The SAME action taken by a partner was audited and by Oxy staff was not, so
    // the trail recorded the delegated tier and was blind to the privileged one —
    // backwards. Publishing puts an app in front of a customer's users; who did it
    // is exactly the question an incident asks first.
    let entry = lifecycle.published_entry(&user, &updated);
    oxy_surface_core::audit::record_best_effort(&db, entry).await;

    Ok(Json(promote_response(&db, updated, &org.slug).await))
}

/// The promote/rollback answer: the app, plus the staging-pin notice when the
/// build now live carried a pin. Live ignores the pin — this only says so.
async fn promote_response(
    db: &sea_orm::DatabaseConnection,
    app: apps::Model,
    org_slug: &str,
) -> PromoteResponse {
    let live = crate::custom_apps_environments::pointer(
        db,
        app.id,
        &oxy_surface_core::custom_app_environment::AppEnvironment::Production,
    )
    .await
    .unwrap_or_else(|e| {
        tracing::warn!(app_id = %app.id, "promote_response: production's build unreadable: {e}");
        None
    });
    let semantic_pin = match live {
        Some(build) => crate::custom_apps_staging_pin::pin_drift(db, build).await,
        None => None,
    };
    PromoteResponse {
        app: AppResponse::from_model_with_org(app, org_slug),
        semantic_pin,
        warnings: Vec::new(),
    }
}

/// Unpublish: null out `published_at`. Non-app-admins lose access on
/// next request; the bundle itself stays untouched.
pub async fn unpublish_app(
    _: oxy_surface_core::agent_refusal::RefuseSandboxAgent,
    State(lifecycle): State<Arc<dyn AppLifecycle>>,
    user: oxy_surface_core::audit::RequestActor,
    Path(id): Path<Uuid>,
) -> Result<Json<AppResponse>, StatusCode> {
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("unpublish_app DB connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let updated = lifecycle.unpublish(&db, id, &user).await?;
    crate::custom_apps_auth::invalidate_access_cache();
    let org = load_org(&db, updated.org_id).await.map_err(|e| e.status)?;

    // Taking a customer's app DOWN is at least as auditable as putting it up.
    let entry = lifecycle.unpublished_entry(&user, &updated);
    oxy_surface_core::audit::record_best_effort(&db, entry).await;

    Ok(Json(AppResponse::from_model_with_org(updated, &org.slug)))
}

/// `POST /api/customer-apps/{id}/rollback` — the console's "Make live" of any
/// retained build. The build must belong to this app; production then moves
/// to it through the one production-pointer function
/// (`custom_apps_promote::move_production`): a build staging never served is
/// `409 staging_never_served`, one a sandbox agent token published `409
/// draft_published_by_agent`, a failed validation the bare `422` it always
/// was, and the build's pending migrations are applied before the pointer
/// moves (a failure is `migration_failed` with the migration's own status).
/// Unlike `oxyc rollback`, the build need not be one production served: this
/// is how the console makes an older staging build live. An unknown app is
/// `404 app_not_found`; a build id that is not one of this app's (unknown,
/// retired, or another app's — the same answer, so it reveals nothing) is
/// `404 build_not_found`. One `app.rolled_back` audit row.
pub async fn rollback_app(
    _: oxy_surface_core::agent_refusal::RefuseSandboxAgent,
    // The saga's side of the move, the console port (custom-apps split C10a),
    // and what reconciles production's listeners after it (domain CA3).
    (State(lifecycle), State(publisher)): (
        State<Arc<dyn AppLifecycle>>,
        State<oxy_custom_apps::publisher::Publisher>,
    ),
    actor: oxy_surface_core::audit::RequestActor,
    Path(id): Path<Uuid>,
    Json(req): Json<RollbackRequest>,
) -> Result<Json<PromoteResponse>, PromoteRefusal> {
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("rollback_app DB connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let row = Apps::find_by_id(id)
        .one(&db)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or_else(|| rollback_refusal(StatusCode::NOT_FOUND, "app_not_found", "no such app"))?;
    // The build production serves before the move: the audit row's "from".
    let previous = crate::custom_apps_environments::pointer(
        &db,
        row.id,
        &oxy_surface_core::custom_app_environment::AppEnvironment::Production,
    )
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let build = AppBuilds::find_by_id(req.build_id)
        .one(&db)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .filter(|build| build.app_id == id)
        .ok_or_else(|| {
            rollback_refusal(
                StatusCode::NOT_FOUND,
                "build_not_found",
                "this app has no build with that id; it may have been retired by retention",
            )
        })?;
    // A build production never served is held by the promote checks like a
    // promote; the request may carry the override. A publish token never
    // reaches this route. Then the one production-pointer function.
    let reason = req.override_checks.as_ref().map(|o| o.reason.as_str());
    let moved = lifecycle
        .rollback(&db, &actor, (&row, &build), reason)
        .await?;
    crate::custom_apps_auth::invalidate_access_cache();
    // A rollback is never refused over listeners (the move's `Rollback` gate):
    // what it breaks is logged, as the promote route's plan warns it.
    for warning in &moved.warnings {
        tracing::warn!("rollback_app {id}: {warning}");
    }
    // Best effort, as a promote's: a failure is logged, never a failed rollback.
    for warning in publisher
        .events
        .reconcile_production(&db, &moved.app, &build)
        .await
    {
        tracing::warn!("rollback_app {id}: {warning}");
    }
    let org = load_org(&db, moved.app.org_id).await?;
    lifecycle
        .record_rollback(&db, &actor, &moved, (build.id, previous))
        .await;
    let mut response = promote_response(&db, moved.app, &org.slug).await;
    response.warnings = moved.warnings;
    Ok(Json(response))
}

/// A coded refusal for the console's rollback, so it can say why instead of
/// showing a bare status.
fn rollback_refusal(status: StatusCode, code: &'static str, message: &str) -> PromoteRefusal {
    PromoteRefusal::Coded {
        status,
        code,
        message: message.to_string(),
    }
}
