//! The staff routes over an app's OLTP change stream (`oxyc oltp changes`):
//!
//! - `POST /api/customer-apps/{id}/oltp-changes/resync`: re-baseline an app's
//!   captured tables, over the relay's resync (through the
//!   `OltpChangeStatus` port, custom-apps split C5-prep).
//! - `PUT …/oltp-changes/interval`: pace the app's org's production passes to
//!   at least `seconds` apart, or back to the relay's own cadence with `null`
//!   ([`marks::set_interval`]).
//! - `POST …/oltp-changes/sync`: nudge the org's production mark and queue a
//!   pass now. A queued pass runs whatever the interval says: the interval
//!   paces only what the sweep queues.
//! - `GET …/oltp-changes/status`: the org's mark, the app's holds and, with
//!   `?backlog=true`, the rows waiting in its store
//!   (`oxy_custom_apps_data::oltp_changes::status`, and the backlog through
//!   the port).
//!
//! The org is always the app's, so every route is keyed the same way. Staff
//! only: none is on a publish token's allow-list, the writes refuse a sandbox
//! agent token in the handler, and each write is audited (the resync and the
//! interval before and after).

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use entity::prelude::Apps;
use oxy_access::staff::admin_scope::AdminScope;
use oxy_oltp::schema::app_writer_name;
use oxy_platform::db::establish_connection;
use oxy_surface_core::audit::{self, RequestActor};
use sea_orm::{DatabaseConnection, EntityTrait};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use oxy_custom_apps_data::oltp_changes::relay_marks as marks;
use oxy_custom_apps_data::oltp_changes::relay_vocab::PRODUCTION;
use oxy_custom_apps_data::oltp_changes::resync::{ResyncError, ResyncReport, ResyncRequest};
use oxy_custom_apps_data::oltp_changes::status::{self, Status};
use oxy_custom_apps_data::ports::OltpChangeStatus;
use std::sync::Arc;

type Refusal = (StatusCode, String);

fn internal<E>(_: E) -> Refusal {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal error".to_owned(),
    )
}

fn status_of(e: &ResyncError) -> StatusCode {
    match e {
        ResyncError::Off | ResyncError::Restamping | ResyncError::Bumped => StatusCode::CONFLICT,
        ResyncError::NotProduction(_) => StatusCode::BAD_REQUEST,
        ResyncError::NoCapture | ResyncError::UnknownTable(_) => StatusCode::NOT_FOUND,
        ResyncError::Infra(_) | ResyncError::AfterDiscard { .. } => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

/// One audit row of a staff action: `actor` on `app`, `ok` or failed.
struct Audit<'a> {
    actor: &'a RequestActor,
    app: &'a entity::apps::Model,
    ok: bool,
}

impl Audit<'_> {
    async fn record(
        &self,
        db: &DatabaseConnection,
        action: &'static str,
        metadata: serde_json::Value,
    ) {
        let entry = audit::AuditEntry::for_request(self.actor, action)
            .org(self.app.org_id)
            .target("app", self.app.id.to_string(), self.app.slug.clone())
            .metadata(metadata);
        let entry = if self.ok {
            entry
        } else {
            entry.failure(format!("{action} was refused or failed"))
        };
        audit::record_best_effort(db, entry).await;
    }
}

/// The app `id`, if the caller's staff grant reaches its org; a not-found
/// either way, so an operator out of scope learns nothing.
async fn app_in_scope(
    scope: &AdminScope,
    db: &DatabaseConnection,
    id: Uuid,
) -> Result<entity::apps::Model, Refusal> {
    let app = Apps::find_by_id(id)
        .one(db)
        .await
        .map_err(internal)?
        .ok_or((StatusCode::NOT_FOUND, "not found".to_owned()))?;
    scope
        .require(app.org_id)
        .map_err(|s| (s, "not found".to_owned()))?;
    Ok(app)
}

/// The routes, merged into the app admin router (and so behind its guards).
pub fn routes() -> axum::Router<crate::CustomAppsState> {
    axum::Router::new()
        .route("/{id}/oltp-changes/resync", axum::routing::post(resync))
        .route(
            "/{id}/oltp-changes/interval",
            axum::routing::put(set_interval),
        )
        .route("/{id}/oltp-changes/sync", axum::routing::post(sync))
        .route("/{id}/oltp-changes/status", axum::routing::get(get_status))
}

pub async fn resync(
    _: oxy_surface_core::agent_refusal::RefuseSandboxAgent,
    // The relay's port and the staff scope, one extractor (custom-apps split
    // C5-prep): extracted in this order, as two arguments were.
    (State(relay), scope): (State<Arc<dyn OltpChangeStatus>>, AdminScope),
    actor: RequestActor,
    Path(id): Path<Uuid>,
    Json(body): Json<ResyncRequest>,
) -> Result<Json<ResyncReport>, Refusal> {
    let db = establish_connection().await.map_err(internal)?;
    let app = app_in_scope(&scope, &db, id).await?;
    let table = body.table.as_deref();
    let started = json!({ "app": app.slug, "table": table });
    Audit {
        actor: &actor,
        app: &app,
        ok: true,
    }
    .record(&db, "oltp.changes.resync_started", started)
    .await;

    let out = match body.environment.as_deref().unwrap_or(PRODUCTION) {
        PRODUCTION => relay.resync(&db, app.org_id, &app.slug, table).await,
        other => Err(ResyncError::NotProduction(other.to_owned())),
    };
    let metadata = match &out {
        Ok(r) => json!({
            "app": app.slug,
            "writer": r.writer,
            "requested": r.requested,
            "released": r.released,
            "discarded": r.discarded,
        }),
        Err(ResyncError::AfterDiscard { discarded, cause }) => {
            json!({ "app": app.slug, "table": table, "discarded": discarded, "error": cause })
        }
        Err(e) => json!({ "app": app.slug, "table": table, "error": e.to_string() }),
    };
    Audit {
        actor: &actor,
        app: &app,
        ok: out.is_ok(),
    }
    .record(&db, "oltp.changes.resynced", metadata)
    .await;
    out.map(Json).map_err(|e| (status_of(&e), e.to_string()))
}

/// The body of `PUT …/oltp-changes/interval`: `null` clears the interval.
#[derive(Debug, Default, Deserialize)]
pub struct IntervalRequest {
    #[serde(default)]
    pub seconds: Option<i32>,
}

/// The interval the org's production mark now has.
#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IntervalSet {
    pub org_id: Uuid,
    pub seconds: Option<i32>,
}

/// Pace the app's org's production passes to `seconds`, or clear the pace.
/// Not gated on `oltp_changes`: staff set it before turning the flag on, so
/// the org's first pass is already paced.
pub async fn set_interval(
    _: oxy_surface_core::agent_refusal::RefuseSandboxAgent,
    scope: AdminScope,
    actor: RequestActor,
    Path(id): Path<Uuid>,
    Json(body): Json<IntervalRequest>,
) -> Result<Json<IntervalSet>, Refusal> {
    if body
        .seconds
        .is_some_and(|s| !(0..=marks::MAX_INTERVAL_SECS).contains(&s))
    {
        return Err((
            StatusCode::BAD_REQUEST,
            format!(
                "seconds must be between 0 and {}, or null to clear",
                marks::MAX_INTERVAL_SECS
            ),
        ));
    }
    let db = establish_connection().await.map_err(internal)?;
    let app = app_in_scope(&scope, &db, id).await?;
    let previous = marks::interval(&db, app.org_id, PRODUCTION)
        .await
        .map_err(internal)?;
    let metadata = |error: Option<String>| {
        json!({
            "app": app.slug,
            "seconds": body.seconds,
            "previous": previous.map(|d| d.as_secs()),
            "error": error,
        })
    };
    let audit = |ok| Audit {
        actor: &actor,
        app: &app,
        ok,
    };
    audit(true)
        .record(&db, "oltp.changes.interval_started", metadata(None))
        .await;
    let out = marks::set_interval(&db, app.org_id, PRODUCTION, body.seconds).await;
    let error = out.as_ref().err().map(ToString::to_string);
    audit(out.is_ok())
        .record(&db, "oltp.changes.interval_set", metadata(error))
        .await;
    out.map_err(internal)?;
    Ok(Json(IntervalSet {
        org_id: app.org_id,
        seconds: body.seconds,
    }))
}

/// Whether `sync` queued a pass: `false` when the org has no app to queue a
/// run under, so nothing could be relayed.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct SyncQueued {
    pub queued: bool,
}

/// Nudge the app's org's production mark and queue a pass now, whatever its
/// interval. `409` while `oltp_changes` is off for the org, since a pass
/// would relay nothing.
pub async fn sync(
    _: oxy_surface_core::agent_refusal::RefuseSandboxAgent,
    State(relay): State<Arc<dyn OltpChangeStatus>>,
    scope: AdminScope,
    actor: RequestActor,
    Path(id): Path<Uuid>,
) -> Result<Json<SyncQueued>, Refusal> {
    let db = establish_connection().await.map_err(internal)?;
    let app = app_in_scope(&scope, &db, id).await?;
    if !oxy_custom_apps_data::oltp_changes::enabled_for(oxy_feature_flags::port(), app.org_id) {
        return Err((
            StatusCode::CONFLICT,
            "the org's oltp_changes flag is off".to_owned(),
        ));
    }
    let out = match marks::nudge(&db, app.org_id, PRODUCTION).await {
        Ok(()) => relay.enqueue_relay(&db, app.org_id, PRODUCTION).await,
        Err(e) => Err(e),
    };
    let metadata = match &out {
        Ok(queued) => json!({ "app": app.slug, "queued": queued }),
        Err(e) => json!({ "app": app.slug, "error": e.to_string() }),
    };
    Audit {
        actor: &actor,
        app: &app,
        ok: out.is_ok(),
    }
    .record(&db, "oltp.changes.synced", metadata)
    .await;
    let queued = out.map_err(internal)?;
    Ok(Json(SyncQueued { queued }))
}

/// `GET …/oltp-changes/status`: `backlog` reads the store.
#[derive(Debug, Default, Deserialize)]
pub struct StatusQuery {
    #[serde(default)]
    pub backlog: bool,
}

/// The app's org's production mark, its writer's holds and, with
/// `?backlog=true` only, its rows waiting in the store: the one part that
/// opens the store, and so wakes a suspended compute.
pub async fn get_status(
    State(relay): State<Arc<dyn OltpChangeStatus>>,
    scope: AdminScope,
    Path(id): Path<Uuid>,
    Query(query): Query<StatusQuery>,
) -> Result<Json<Status>, Refusal> {
    let db = establish_connection().await.map_err(internal)?;
    let app = app_in_scope(&scope, &db, id).await?;
    let mark = status::mark(&db, app.org_id, PRODUCTION)
        .await
        .map_err(internal)?;
    let Some(writer) = app_writer_name(&app.slug) else {
        // A slug no writer can be named for has no stream to hold or log.
        return Ok(Json(Status {
            mark,
            holds: Vec::new(),
            backlog: query.backlog.then(Default::default),
        }));
    };
    let holds = status::holds(&db, app.org_id, PRODUCTION, &writer)
        .await
        .map_err(internal)?;
    let backlog = if query.backlog {
        let rows = relay
            .backlog(&db, app.org_id, &writer)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        Some(rows)
    } else {
        None
    };
    Ok(Json(Status {
        mark,
        holds,
        backlog,
    }))
}
