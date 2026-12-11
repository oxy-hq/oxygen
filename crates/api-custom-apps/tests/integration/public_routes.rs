//! The routes `public_routes()` mounts are the ones `oxy-server` merges beside
//! the public tree, and each is reachable. No database: the Host-resolved health
//! read answers before it authenticates when the `Host` names no custom app, and
//! that is the one answer that needs no credential.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use oxy_api_custom_apps::public_routes;
use tower::ServiceExt;

fn app() -> axum::Router {
    public_routes(crate::custom_apps_state())
}

#[tokio::test]
async fn the_host_resolved_health_read_is_mounted_and_refuses_an_admin_host() {
    let response = app()
        .oneshot(
            Request::builder()
                .uri("/customer-apps/health")
                .header(header::HOST, "app.oxygen-hq.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        StatusCode::NOT_FOUND,
        "a host that names no custom app is told to use the slug-explicit route, \
         not asked for a credential"
    );
}

/// `debug` used to stay in `oxy-app`'s public tree. It moved into this crate
/// with the rest of the custom-app surface, and on into the launcher
/// (`oxy-api-custom-apps-launcher`, custom-apps split C11a), whose public tree
/// is now its only mount. With no database the handler answers (a 500 here),
/// which a missing route never does.
#[tokio::test]
async fn debug_is_mounted_by_the_launcher() {
    let launcher = oxy_server::custom_apps_launcher_door::public_routes(
        oxy_server::custom_apps_launcher_state(&oxy_server::router::bare_app_state()),
    );
    for path in ["/customer-apps/acme/dash/debug"] {
        let response = launcher
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_ne!(
            response.status(),
            StatusCode::NOT_FOUND,
            "{path} is a route of the launcher, not a fallback 404"
        );
    }
}

#[tokio::test]
async fn a_route_this_crate_does_not_mount_is_a_404() {
    for path in [
        "/customer-apps/acme/dash/not-a-route",
        "/webhooks/apps/acme/dash",
    ] {
        let response = app()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
}

/// The tree the sandbox and promote tests drive is built from the seams once;
/// axum panics at build time on a path mounted twice (`Overlapping method route`),
/// which took every test on that fixture down. No database is needed to build it.
#[test]
fn the_flat_api_tree_builds_with_each_custom_app_route_mounted_once() {
    let _ = crate::custom_app_functions_fixture::flat_api_router();
}

/// `/customer-apps/{project_id}/events` is mounted by two crates since
/// custom-apps split C5: the bundle SDK's ingest (`POST`) here, an event's
/// chain (`GET …?root=`) in `oxy-api-custom-apps-data`. `oxy-server` merges the
/// two trees (`custom_apps_public_routes`), and axum merges the two method
/// routers into one route because the path, parameter name included, is the
/// same. Through that merged tree both methods reach a handler: a method that
/// fell out would be a `405`, a path that fell out a `404`. No database: each
/// handler answers (a refusal or a 500), which a missing route never does.
#[tokio::test]
async fn the_shared_events_path_routes_both_methods_through_the_merged_tree() {
    let merged = oxy_server::custom_apps_public_routes(&oxy_server::router::bare_app_state());
    let project = uuid::Uuid::new_v4();
    for method in ["GET", "POST"] {
        let response = merged
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(format!("/customer-apps/{project}/events?root={project}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_ne!(response.status(), StatusCode::NOT_FOUND, "{method}");
        assert_ne!(
            response.status(),
            StatusCode::METHOD_NOT_ALLOWED,
            "{method}"
        );
    }
}

/// The staff event routes are the data surface's since custom-apps split C5,
/// so this crate's own tree no longer mounts them: the merged tree does.
#[tokio::test]
async fn the_staff_event_routes_ride_the_merged_tree_not_this_crate() {
    let path = "/customer-apps/acme/events/types";
    let own = app()
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(own.status(), StatusCode::NOT_FOUND, "{path} in this crate");
    let merged = oxy_server::custom_apps_public_routes(&oxy_server::router::bare_app_state())
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_ne!(
        merged.status(),
        StatusCode::NOT_FOUND,
        "{path} in the merged tree"
    );
}
