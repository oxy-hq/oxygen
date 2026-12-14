//! Session insights' reads take `?environment=` as the logs do, behind the
//! same second gate: a non-production environment's recordings, heatmaps, live
//! view and model-written notes are Oxy staff's screens. The tenant's own app
//! admin reads production's and is refused staging's and every sandbox's.
//!
//! No ClickHouse here, so a read that passes every gate answers `501` — what
//! is under test is who gets that far.

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use oxy_server::custom_apps_serve_door::serve::{insights_ai, replay};
use serde_json::Value;
use tower::ServiceExt;

use super::answer;
use super::readback::{APP, OTHER_APP, PRODUCTION_BUILD, STAGING_BUILD, two_builds};
use crate::custom_app_functions_fixture::{Tenant, seeded_tenant};
use crate::staging_functions::make_guest_staff;

const A_RECORDING: &str = "0b7a1c2e-5d3f-4a6b-8c9d-0e1f2a3b4c5d";

/// Every session-insights read, as `session_insights_routes`
/// (oxy-api-custom-apps-serve) mounts it.
fn router() -> Router {
    Router::new()
        .route(
            "/customer-apps/{org_slug}/{app_slug}/replays",
            get(replay::read::list_replays),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/replays/live",
            get(replay::heatmap::live),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/replays/facets",
            get(replay::facets::replay_facets),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/replays/{recording_id}",
            get(replay::read::get_replay),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/forms",
            get(replay::forms::forms),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/forms/fields",
            get(replay::forms::form_fields),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/heatmap",
            get(replay::heatmap::heatmap),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/heatmap/screens",
            get(replay::heatmap::heatmap_screens),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/insights/ai",
            get(insights_ai::routes::get_insights).post(insights_ai::routes::ask_insight),
        )
}

/// The reads, each with its own query (`{env}` is replaced by the environment
/// asked for).
const READS: [&str; 10] = [
    "replays?{env}",
    "replays?path=/&device=tablet&tag=store%3D7&{env}",
    "replays/facets?{env}",
    "forms?{env}",
    "forms/fields?path=/temps&form=log&{env}",
    "replays/live?{env}",
    "replays/0b7a1c2e-5d3f-4a6b-8c9d-0e1f2a3b4c5d?{env}",
    "heatmap?path=/&{env}",
    "heatmap/screens?{env}",
    "insights/ai?kind=digest&{env}",
];

async fn read(t: &Tenant, app: &str, path: &str) -> (StatusCode, Value) {
    let uri = format!("/customer-apps/{}/{app}/{path}", t.org_slug);
    let request = Request::get(uri).body(Body::empty()).expect("request");
    answer(router().oneshot(request).await.expect("oneshot")).await
}

async fn ask(t: &Tenant, app: &str, environment: &str) -> (StatusCode, Value) {
    let uri = format!("/customer-apps/{}/{app}/insights/ai", t.org_slug);
    let body = serde_json::json!({ "kind": "digest", "hours": 24, "environment": environment });
    let request = Request::post(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("request");
    answer(router().oneshot(request).await.expect("oneshot")).await
}

#[tokio::test]
async fn a_non_production_environments_sessions_are_staff_only() {
    let t = seeded_tenant().await;
    two_builds(&t, APP, PRODUCTION_BUILD, STAGING_BUILD).await;
    two_builds(&t, OTHER_APP, "rb-other-prod", "rb-other-stg").await;
    assert_eq!(A_RECORDING.len(), 36);

    // The guest is the org's Owner: the app's admin, and not Oxy staff.
    // Production's sessions are theirs.
    for read_path in READS {
        for env in ["", "environment=production"] {
            let path = read_path.replace("{env}", env);
            let (status, body) = read(&t, APP, &path).await;
            assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "{path}: {body}");
        }
    }
    let (status, body) = ask(&t, APP, "production").await;
    assert_eq!(
        status,
        StatusCode::NOT_IMPLEMENTED,
        "ask production: {body}"
    );

    // A non-production environment's are not, on every read and on an ask.
    for read_path in READS {
        for env in ["environment=staging", "environment=dev-a1"] {
            let path = read_path.replace("{env}", env);
            let (status, body) = read(&t, APP, &path).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
            assert_eq!(body["error"], "non_production_refused", "{path}: {body}");
        }
    }
    for env in ["staging", "dev-a1"] {
        let (status, body) = ask(&t, APP, env).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "ask {env}: {body}");
    }

    // Oxy staff who may open the app's non-production environments read them.
    // Another app: the reach decision above is cached per (user, app).
    make_guest_staff();
    for read_path in READS {
        let path = read_path.replace("{env}", "environment=staging");
        let (status, body) = read(&t, OTHER_APP, &path).await;
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "staff {path}: {body}");
    }
}
