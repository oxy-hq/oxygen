//! HTTP surface for custom-app usage tracking.
//!
//! Two consumers:
//!
//! 1. **Bundle SDK** — `POST /api/customer-apps/<app_id>/events` lets
//!    `useTrackEvent("export-clicked", {...})` post engineer-tagged
//!    events. Reuses the existing custom-app gate chain (cookie OR
//!    bearer auth, org-membership / app-admin access check), then
//!    validates the event shape and inserts via
//!    [`custom_apps_tracking::record_event`]. Rate limited per
//!    (user, app) to keep a misconfigured `useEffect(track, [])`
//!    loop from DoSing the server.
//!
//! 2. **Admin Activity tab** — three read endpoints serving the
//!    headline card, visitors table, and events table. They are the
//!    console's, `admin::apps::activity` (split from this file in
//!    custom-apps split C11 prep, so the ingest can leave with the launcher).
//!
//! Storage is PostgreSQL — see the design (now embedded in
//! `internal-docs/customer-apps.md` §13) for the rationale — and, for a
//! workspace whose usage backfill has finished, its own Airhouse. The three
//! Activity reads go through [`oxy_custom_apps::usage_reads`], which makes that
//! choice; the report mail makes it the same way.

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use entity::apps;
use oxy_custom_apps::usage_airhouse::UsageSink;
use oxy_platform::db::establish_connection;
use oxy_surface_core::rate_limit::Deferred;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QuerySelect};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::custom_apps_gates::check_custom_app_gates;
use oxy_custom_apps::tracking::{self as custom_apps_tracking, EventError};

// ── Rate limit (per user+app) ───────────────────────────────────────────

/// 60 events / minute / (user, app) — generous for "track every
/// meaningful interaction" but blocks a misconfigured
/// `useEffect(track, [])` loop. Shared across replicas through
/// `oxy_surface_core::rate_limit`, without making an event wait for the
/// database: the verdict is this replica's count plus the last verdict
/// the shared table gave, and the calls are written once per key per
/// second by one flusher task ([`Deferred`]) — this is a telemetry
/// route, and its own write is already batched the same way by the
/// usage queue. Until 2026-11 it was a per-process bucket and N
/// replicas meant N budgets.
const RATE_PER_MIN: u64 = 60;
const RATE_WINDOW: Duration = Duration::from_secs(60);

static LIMITER: Deferred = Deferred::new(&oxy_platform::ProcessPlatformDb);

/// Returns `true` when the (user, app) pair has burned through its
/// per-minute allowance, `false` when there's still budget. Records
/// the new tick on the way through; never waits.
fn would_exceed_rate(user_id: Uuid, app_id: Uuid) -> bool {
    LIMITER.over(
        format!("events:{user_id}:{app_id}"),
        RATE_PER_MIN,
        RATE_WINDOW,
    )
}

// ── Bundle endpoint: POST /events ───────────────────────────────────────

/// Bundle SDK request body. `payload` is engineer-defined JSON; the
/// server validates only the shape (object, ≤ 4 KiB). `session_id` is
/// optional — when absent the server falls back to the session cookie
/// (set by the HTML serve) or mints a fresh one. The cookie path is
/// the common case; explicit field is for SSR-side calls where the
/// SDK has the session id in hand from `window.__OXY_APP__`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventRequest {
    pub event_name: String,
    #[serde(default = "default_payload")]
    pub payload: serde_json::Value,
    #[serde(default)]
    pub session_id: Option<Uuid>,
    /// The `apps.id` the bundle was served as (`window.__OXY_APP__.appId`),
    /// sent by an SDK whose `useOxyApp()` returns `appId` (see the SDK
    /// changelog). The route is keyed by workspace and a workspace can publish
    /// several apps, so without this the server had to GUESS which one the
    /// event belonged to. Optional for bundles built against an older SDK.
    #[serde(default)]
    pub app_id: Option<Uuid>,
}

/// Why [`resolve_event_app`] would not name an app for an event.
#[derive(Debug, PartialEq, Eq)]
pub enum EventAppRefusal {
    /// The body named an app that is not published from this workspace, or one
    /// the sender cannot open. One answer for both on purpose — the gate above
    /// decided the caller reaches this WORKSPACE's data, not any app's, and a
    /// restricted app must not be probeable by name from a workspace it shares.
    NotYours,
    /// No body-named app and the workspace has published nothing.
    NoneInWorkspace,
    /// No body-named app and the workspace publishes more than one, so any
    /// pick would write one app's numbers into another's Activity tab.
    Ambiguous,
    Db(String),
}

/// Which app an event belongs to.
///
/// The route is keyed by `project_id` — a WORKSPACE, like the rest of the bundle
/// SDK surface (/query, /semantic-query, …) — and a workspace can publish
/// several apps, so the event has to say which one it is for. A bundle whose
/// SDK sends `app_id` names it, and the name is honoured only if that app is
/// published from THIS workspace **and the sender can open it**: the
/// workspace-keyed gate proves reach into the workspace's data, not into every
/// app there, and a restricted app's audience is decided by
/// [`oxy_custom_apps::auth::user_can_access_app`] — the same cached check the
/// shell and every function invoke run. The client naming a resource is exactly
/// when the resource-level check has to run.
///
/// Without `app_id` (an older bundle, or `pnpm dev` with no injected identity)
/// the event is attributed only when the workspace publishes exactly one app,
/// and only if the sender can open it. With several there is nothing to go
/// on: the event is refused ([`EventAppRefusal::Ambiguous`]) rather than
/// written to whichever app sorts first, as it used to be.
pub async fn resolve_event_app(
    db: &sea_orm::DatabaseConnection,
    project_id: Uuid,
    caller: &oxy_access::Caller,
    app_id: Option<Uuid>,
) -> Result<apps::Model, EventAppRefusal> {
    let db_err = |e: sea_orm::DbErr| EventAppRefusal::Db(e.to_string());
    let app = match app_id {
        Some(app_id) => apps::Entity::find_by_id(app_id)
            .filter(apps::Column::ProjectId.eq(project_id))
            .one(db)
            .await
            .map_err(db_err)?
            .ok_or(EventAppRefusal::NotYours)?,
        None => only_app_in(db, project_id).await?,
    };
    let can_open = oxy_custom_apps::auth::user_can_access_app(db, caller, &app)
        .await
        .map_err(db_err)?;
    if can_open {
        Ok(app)
    } else {
        Err(EventAppRefusal::NotYours)
    }
}

/// The workspace's one published app, for an event that did not name one.
async fn only_app_in(
    db: &sea_orm::DatabaseConnection,
    project_id: Uuid,
) -> Result<apps::Model, EventAppRefusal> {
    let mut found = apps::Entity::find()
        .filter(apps::Column::ProjectId.eq(project_id))
        .limit(2)
        .all(db)
        .await
        .map_err(|e| EventAppRefusal::Db(e.to_string()))?;
    match found.len() {
        0 => Err(EventAppRefusal::NoneInWorkspace),
        1 => Ok(found.remove(0)),
        _ => {
            tracing::debug!(%project_id, "event ingest without app_id in a multi-app workspace");
            Err(EventAppRefusal::Ambiguous)
        }
    }
}

fn default_payload() -> serde_json::Value {
    serde_json::json!({})
}

#[derive(Debug, Serialize)]
pub struct EventAck {
    pub id: Uuid,
}

#[derive(Serialize)]
struct ApiErr {
    message: String,
}

fn err(status: StatusCode, msg: impl Into<String>) -> axum::response::Response {
    use axum::response::IntoResponse;
    (
        status,
        Json(ApiErr {
            message: msg.into(),
        }),
    )
        .into_response()
}

/// `POST /api/customer-apps/<app_id>/events` — bundle SDK ingest.
#[tracing::instrument(skip_all, fields(project_id = %project_id))]
pub async fn post_event(
    State(sink): State<Arc<dyn UsageSink>>,
    Path(project_id): Path<Uuid>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let ctx = match check_custom_app_gates(&headers, project_id).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let req: EventRequest = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(e) => return err(StatusCode::BAD_REQUEST, format!("bad body: {e}")),
    };
    // `oxy-*` belongs to the platform's own auto-instrumentation, which writes
    // through `__oxy/beacon` instead. Refused here — and refused with an
    // explanation, because an author who picked the name did so innocently and
    // the fix is a rename.
    if custom_apps_tracking::is_reserved_event_name(&req.event_name) {
        return err(
            StatusCode::BAD_REQUEST,
            format!(
                "event names starting with `{}` are reserved for Oxy's built-in \
                 analytics (pageviews, web vitals, engagement, errors), so your rows \
                 don't merge with the platform's in the Activity tab. Rename the event.",
                custom_apps_tracking::RESERVED_EVENT_PREFIX
            ),
        );
    }

    // Which app — see `resolve_event_app`. Two 404s with different sentences:
    // an author debugging a stale `app_id` must not be told their workspace
    // has no apps at all.
    let db = match establish_connection().await {
        Ok(d) => d,
        Err(e) => {
            tracing::error!("event ingest DB connect failed: {e}");
            return err(StatusCode::INTERNAL_SERVER_ERROR, "DB unavailable");
        }
    };
    let app = match resolve_event_app(
        &db,
        ctx.project_id,
        &oxy_access::Caller::from_user(&ctx.user),
        req.app_id,
    )
    .await
    {
        Ok(a) => a,
        Err(EventAppRefusal::NotYours) => {
            return err(
                StatusCode::NOT_FOUND,
                "app_id names an app that is not published from this workspace, or one you cannot open",
            );
        }
        Err(EventAppRefusal::NoneInWorkspace) => {
            return err(StatusCode::NOT_FOUND, "no app registered for this project");
        }
        Err(EventAppRefusal::Ambiguous) => {
            return err(
                StatusCode::BAD_REQUEST,
                "this workspace publishes several apps, so the event must name one in app_id; \
                 rebuild the bundle against a current @oxy-hq/sdk",
            );
        }
        Err(EventAppRefusal::Db(e)) => {
            tracing::error!("event ingest app lookup: {e}");
            return err(StatusCode::INTERNAL_SERVER_ERROR, "lookup failed");
        }
    };

    if would_exceed_rate(ctx.user.id, app.id) {
        return err(
            StatusCode::TOO_MANY_REQUESTS,
            format!("rate limit: {RATE_PER_MIN} events / minute / app"),
        );
    }

    // Session id precedence: explicit body field → cookie → fresh mint.
    let session_id = req
        .session_id
        .or_else(|| custom_apps_tracking::session_id_from_headers(&headers))
        .unwrap_or_else(Uuid::new_v4);

    let result = custom_apps_tracking::record_event(
        (&db, sink.as_ref()),
        app.id,
        ctx.user.id,
        ctx.user.label().to_string(),
        session_id,
        req.event_name,
        req.payload,
        // Always production: the environment guard refuses this write from any
        // other environment's host before it reaches here.
        "production",
    )
    .await;

    match result {
        Ok(id) => {
            use axum::response::IntoResponse;
            (StatusCode::CREATED, Json(EventAck { id })).into_response()
        }
        Err(EventError::BadName(_)) | Err(EventError::NotAnObject) => {
            err(StatusCode::BAD_REQUEST, result.unwrap_err().to_string())
        }
        Err(EventError::PayloadTooLarge) => err(
            StatusCode::PAYLOAD_TOO_LARGE,
            result.unwrap_err().to_string(),
        ),
        Err(EventError::Db(msg)) => {
            tracing::error!("event ingest insert failed: {msg}");
            err(StatusCode::INTERNAL_SERVER_ERROR, "insert failed")
        }
    }
}
