//! The change stream's staff routes beside `resync` (`oxyc oltp changes
//! interval | sync | status`), each at its production path behind the admin
//! mount's own guard stack, `admin::apps::guarded`, under real
//! authentication as the built-in guest. Staff standing comes from
//! `OXY_OWNER` ([`make_guest_staff`]); nextest runs each test in its own
//! process, so a test that leaves it unset sees the guest as the org's Owner
//! and nothing more. The orgs here have no OLTP store, so a route that opened
//! one would fail.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::middleware;
use axum::routing::{get, post, put};
use oxy_api_custom_apps::admin::apps::guarded;
use oxy_authn::middleware::{AuthState, auth_middleware};
use oxy_custom_apps_data::oltp_changes::relay_marks::{nudge, set_interval};
use oxy_custom_apps_data::ports::OltpChangeStatus;
use oxy_server::custom_apps_data_door::oltp_changes::PlatformOltpChangeStatus;
use oxy_server::custom_apps_data_door::oltp_changes::relay::holds::{self, HoldKey, HoldKind};
use oxy_server::custom_apps_operate_door::oltp_changes;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::app_environments_phase_1b::make_guest_staff;
use crate::custom_app_functions_fixture::{Tenant, publish_app, seeded_tenant, throwaway_org};
use crate::custom_app_functions_shape_zoo::{compile, write_config};
use crate::oltp_changes_marks::{ENV, enable_oltp_changes, queued_relays};

/// The paths as `admin::apps::oltp_changes::routes()` registers them, below
/// the mount (`/api/customer-apps`).
const INTERVAL_ROUTE: &str = "/{id}/oltp-changes/interval";
const SYNC_ROUTE: &str = "/{id}/oltp-changes/sync";
const STATUS_ROUTE: &str = "/{id}/oltp-changes/status";

/// The three routes behind the admin stack and authentication, over the
/// relay's one port adapter, as `oxy-server` mounts them.
fn router() -> Router {
    let relay: Arc<dyn OltpChangeStatus> = Arc::new(PlatformOltpChangeStatus {
        queue: oxy_server::runtime_host::task_queue(),
    });
    let apps = guarded(
        Router::new()
            .route(INTERVAL_ROUTE, put(oltp_changes::set_interval))
            .route(SYNC_ROUTE, post(oltp_changes::sync))
            .route(STATUS_ROUTE, get(oltp_changes::get_status))
            .with_state(relay),
        &crate::workspace_ports::platform_db(),
    );
    Router::new()
        .nest("/api/customer-apps", apps)
        .layer(middleware::from_fn_with_state(
            AuthState::built_in(
                oxy_authn::token::SandboxAgent::Refuse,
                oxy_authn::ports::AuthPlatform::new(oxy_platform::ProcessPlatformDb),
            ),
            auth_middleware,
        ))
}

/// `method /api/customer-apps/{app}/oltp-changes/{tail}`, as the guest.
async fn send(method: &str, app: Uuid, tail: &str, body: Option<Value>) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(format!("/api/customer-apps/{app}/oltp-changes/{tail}"));
    let request = match body {
        Some(json) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json.to_string())),
        None => request.body(Body::empty()),
    }
    .expect("request");
    let response = router().oneshot(request).await.expect("oneshot");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("read body");
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// An org of its own with a published app, which a relay's run is queued
/// under: the org's tenant and the app's id and slug.
async fn org_with_app() -> (Tenant, Uuid, String) {
    let t = throwaway_org(&seeded_tenant().await).await;
    let root = write_config("  - name: duck\n    type: duckdb\n    path: changes.duckdb\n");
    let workspace = compile(&t, root.path()).await;
    let slug = format!("oltp-staff-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let app = publish_app(&t, &slug, workspace, &[]).await.app_id;
    (t, app, slug)
}

/// The production mark's `min_interval_secs`, or `None` with no mark at all.
async fn mark_interval(db: &DatabaseConnection, org_id: Uuid) -> Option<Option<i32>> {
    db.query_one_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT min_interval_secs FROM oltp_change_relays \
          WHERE org_id = $1 AND environment = $2",
        [org_id.into(), ENV.into()],
    ))
    .await
    .expect("read the mark")
    .map(|row| {
        row.try_get("", "min_interval_secs")
            .expect("min_interval_secs")
    })
}

/// The guest is the org's Owner but not staff: the admin stack refuses every
/// route, and no mark is made.
#[tokio::test]
async fn interval_requires_staff() {
    let (t, app, _) = org_with_app().await;
    let (status, body) = send("PUT", app, "interval", Some(json!({ "seconds": 300 }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(mark_interval(&t.db, t.org_id).await, None, "no mark");
    let (status, _) = send("POST", app, "sync", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send("GET", app, "status", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// Staff set the app's org's interval, making its mark, then clear it. A
/// value below zero or past a day is a 400 that writes nothing: no mark
/// before one exists, and the interval it had after. The column has no
/// `CHECK`, so this route is the bound.
#[tokio::test]
async fn interval_sets_and_clears() {
    let (t, app, _) = org_with_app().await;
    make_guest_staff();
    for seconds in [-1, 86_401] {
        let (status, body) =
            send("PUT", app, "interval", Some(json!({ "seconds": seconds }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{seconds}: {body}");
        assert_eq!(mark_interval(&t.db, t.org_id).await, None, "no mark");
    }
    let (status, body) = send("PUT", app, "interval", Some(json!({ "seconds": 86_400 }))).await;
    assert_eq!(status, StatusCode::OK, "a day is allowed: {body}");
    let (status, body) = send("PUT", app, "interval", Some(json!({ "seconds": 300 }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({ "orgId": t.org_id.to_string(), "seconds": 300 })
    );
    assert_eq!(mark_interval(&t.db, t.org_id).await, Some(Some(300)));

    for seconds in [-1, 86_401] {
        let (status, body) =
            send("PUT", app, "interval", Some(json!({ "seconds": seconds }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{seconds}: {body}");
        assert_eq!(mark_interval(&t.db, t.org_id).await, Some(Some(300)));
    }

    let (status, body) = send("PUT", app, "interval", Some(json!({ "seconds": null }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["seconds"], Value::Null);
    assert_eq!(mark_interval(&t.db, t.org_id).await, Some(None));
}

/// With `oltp_changes` on, sync nudges the org's production mark and queues
/// one pass, whatever its interval.
#[tokio::test]
async fn sync_queues_a_pass_when_flag_on() {
    let (t, app, _) = org_with_app().await;
    make_guest_staff();
    enable_oltp_changes(&t).await;
    set_interval(&t.db, t.org_id, ENV, Some(3600))
        .await
        .expect("a long interval");
    let (status, body) = send("POST", app, "sync", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "queued": true }));
    assert_eq!(queued_relays(&t.db, t.org_id).await, 1);
    let (_, shown) = send("GET", app, "status", None).await;
    assert!(shown["mark"]["nudgedAt"].is_string(), "nudged: {shown}");
}

/// With the flag off, sync is a conflict that nudges and queues nothing.
#[tokio::test]
async fn sync_conflicts_when_flag_off() {
    let (t, app, _) = org_with_app().await;
    make_guest_staff();
    let (status, body) = send("POST", app, "sync", None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(mark_interval(&t.db, t.org_id).await, None, "no mark");
    assert_eq!(queued_relays(&t.db, t.org_id).await, 0);
}

/// Status reads the platform database alone: the org's mark, with its
/// interval, and the app's writer's holds (not another writer's), with no
/// backlog unless asked for. The org has no store, so a read of one would
/// have failed the request.
#[tokio::test]
async fn status_reports_mark_and_holds_without_touching_the_store() {
    let (t, app, slug) = org_with_app().await;
    make_guest_staff();
    nudge(&t.db, t.org_id, ENV).await.expect("nudge");
    set_interval(&t.db, t.org_id, ENV, Some(300))
        .await
        .expect("set");
    let writer = slug.replace('-', "_");
    for (writer, table, kind, reason) in [
        (writer.as_str(), Some("leases"), HoldKind::Table, "renamed"),
        (writer.as_str(), None, HoldKind::Target, "no airhouse"),
        (
            "app_other",
            Some("leases"),
            HoldKind::Table,
            "another writer's",
        ),
    ] {
        let key = HoldKey {
            org_id: t.org_id,
            environment: ENV,
            writer,
            table,
            kind,
        };
        holds::hold(&t.db, key, reason).await.expect("hold");
    }

    let (status, body) = send("GET", app, "status?backlog=false", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mark = &body["mark"];
    assert_eq!(mark["minIntervalSecs"], 300, "{body}");
    assert_eq!(mark["failures"], 0);
    assert!(mark["nudgedAt"].is_string() && mark["pendingSince"].is_string());
    assert_eq!(mark["drainStartedAt"], Value::Null);
    assert_eq!(mark["retryAfter"], Value::Null);
    let holds: Vec<(Value, Value)> = body["holds"]
        .as_array()
        .expect("holds")
        .iter()
        .map(|h| (h["table"].clone(), h["reason"].clone()))
        .collect();
    assert_eq!(
        holds,
        vec![
            (Value::Null, json!("no airhouse")),
            (json!("leases"), json!("renamed")),
        ]
    );
    assert!(body["holds"][0]["since"].is_string());
    assert_eq!(body["backlog"], Value::Null);
}
