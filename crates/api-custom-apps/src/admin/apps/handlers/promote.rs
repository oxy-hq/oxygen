//! Publish, unpublish and rollback: the moves of an app's production pointer.

use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use entity::apps;
use entity::prelude::{AppBuilds, Apps};
use oxy_platform::db::establish_connection;
use sea_orm::EntityTrait;
use uuid::Uuid;

use crate::admin::apps::dto::*;
use crate::admin::apps::ops::*;

// `pub`: the extracted `oxy-api-partner-console` surface publishes/unpublishes a
// client's app through these.
use crate::custom_apps_console_moves::{AppOpError, publish_one_asking, unpublish_one};
// `pub`, beside `publish_one`: whoever calls it says who records the audit row.
use crate::custom_apps_agent_built::PromoteRefusal;
use crate::custom_apps_promote::MoveChecks;
use crate::custom_apps_promote::audit::{published_entry, unpublished_entry};
use oxy_custom_apps::promotion::AuditedBy;

/// Publish: point the published channel at the current draft build (see
/// [`publish_one`]) and stamp `published_at = now()` so the customer-facing
/// auth gate flips and the workspace sidebar picks up the entry.
///
/// The body is optional: `{"override_checks": {"reason": "…"}}` makes the draft
/// live past the promote checks gate (`custom_apps_promote::checks_override`).
pub async fn publish_app(
    // With what the move runs its steps through (domain CA3).
    (_, axum::extract::State(publisher)): (
        oxy_surface_core::agent_refusal::RefuseSandboxAgent,
        axum::extract::State<oxy_custom_apps::publisher::Publisher>,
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
    let checks = MoveChecks {
        override_checks: asked.override_checks.as_ref(),
        publish_token: marker.is_some(),
    };
    // A bare status, as always — but for a draft a sandbox agent token
    // published, which is `409 draft_published_by_agent` with who and what to do.
    let updated =
        publish_one_asking((&db, &publisher), id, &user, AuditedBy::Caller, checks).await?;
    crate::custom_apps_auth::invalidate_access_cache();
    let org = load_org(&db, updated.org_id).await?;

    // The SAME action taken by a partner was audited and by Oxy staff was not, so
    // the trail recorded the delegated tier and was blind to the privileged one —
    // backwards. Publishing puts an app in front of a customer's users; who did it
    // is exactly the question an incident asks first.
    oxy_surface_core::audit::record_best_effort(&db, published_entry(&user, &updated)).await;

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
    user: oxy_surface_core::audit::RequestActor,
    Path(id): Path<Uuid>,
) -> Result<Json<AppResponse>, StatusCode> {
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("unpublish_app DB connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let updated = unpublish_one(&db, id, &user, AuditedBy::Caller)
        .await
        .map_err(|e| e.status)?;
    crate::custom_apps_auth::invalidate_access_cache();
    let org = load_org(&db, updated.org_id).await.map_err(|e| e.status)?;

    // Taking a customer's app DOWN is at least as auditable as putting it up.
    oxy_surface_core::audit::record_best_effort(&db, unpublished_entry(&user, &updated)).await;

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
    // What the move runs its steps through (domain CA3).
    axum::extract::State(publisher): axum::extract::State<oxy_custom_apps::publisher::Publisher>,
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
    // reaches this route.
    let checks = MoveChecks {
        override_checks: req.override_checks.as_ref(),
        publish_token: false,
    };
    let checks = checks
        .ask(&db, &actor, &row)
        .await
        .map_err(|e| PromoteRefusal::from(AppOpError::from(e)))?;
    let mv = crate::custom_apps_promote::ProductionMove {
        app_id: id,
        build: build.id.into(),
        action: crate::custom_apps_environments::EnvAction::Rollback,
        actor: Some(actor.user.id),
        actor_via: crate::custom_apps_promote::second_person::via_of(&actor.user),
        expect_current: None,
        refuse_same: false,
        break_listeners: false,
        checks,
    };
    let moved = crate::custom_apps_promote::move_production(&db, &publisher, &mv)
        .await
        .map_err(|e| {
            tracing::warn!("rollback_app {id} refused: {e}");
            PromoteRefusal::from(AppOpError::from(e))
        })?;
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
    crate::custom_apps_promote::act::record_move(
        &db,
        &actor,
        crate::custom_apps_promote::blockers::Act::Rollback,
        (
            &moved.app,
            &oxy_surface_core::custom_app_environment::AppEnvironment::Production,
        ),
        None,
        (build.id, previous),
        &moved.warnings,
    )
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
