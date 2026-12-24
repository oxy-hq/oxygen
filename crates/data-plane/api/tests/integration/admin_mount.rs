//! The staff console's per-org data-plane sections, OLTP and Airhouse, are
//! mounted, each behind the capability it had in `oxy-app`. Moved from
//! `oxy-app`'s `admin::tests::{oltp_admin_routes_are_mounted_on_the_real_router,
//! airhouse_admin_routes_are_mounted_on_the_real_router}` with the sections
//! (admin split, PR 4), and from `oxy-api-tenancy`'s
//! `admin_data_plane_mount.rs` with them again (crate-depth B2). The served
//! composition, with the staff door and the
//! capability layers, is driven in `oxy-server`'s `served_router_tests`.
//!
//! No auth setup: every handler here takes an `AuthenticatedUserExtractor`
//! (or the `RequestActor` built on it), which rejects before the handler body
//! runs, so a mounted route answers something other than 404 and an unmounted
//! path answers axum's 404. That is the discriminator, and the controls at the
//! end of each test prove it discriminates.

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

/// The sections the way the admin seam mounts them: relative to `/admin`.
fn admin_tree() -> Router {
    Router::new().nest(
        "/admin",
        oxy_api_data_plane::admin_oltp_routes().merge(oxy_api_data_plane::admin_airhouse_routes()),
    )
}

/// The same guard for the per-org OLTP routes, which shipped 404ing.
///
/// They were declared as `/admin/orgs/{id}/oltp` while `admin::router()` is
/// already nested under `/admin` in `router::global` — so the real path was
/// `/admin/admin/orgs/...`. It compiled, the handler was reachable in
/// principle, and every request 404'd. Nothing but driving the real router
/// catches a doubled prefix.
#[tokio::test]
async fn oltp_admin_routes_are_mounted_on_the_real_router() {
    let real_router = admin_tree();
    let org = "d9830be4-c6a4-4c1c-9c1e-000000000002";

    for (method, path) in [
        // All seven, not the original three. The three that matter most to
        // get wrong sit together: visibility grants analytics read access to
        // a tenant's live tables, `deprovision-writer` drops one app's
        // schema, and the DELETE destroys the whole database. The last two
        // are one path segment apart and differ by the entire tenant, which
        // is why both are pinned here rather than trusted to review.
        // `GET /oltp` additionally changed crates when the scope-fenced shim
        // took over the mount.
        ("GET", "/admin/oltp".to_string()),
        ("GET", format!("/admin/orgs/{org}/oltp")),
        ("POST", format!("/admin/orgs/{org}/oltp/test-connection")),
        ("POST", format!("/admin/orgs/{org}/oltp/provision")),
        ("POST", format!("/admin/orgs/{org}/oltp/credentials")),
        ("POST", format!("/admin/orgs/{org}/oltp/visibility")),
        ("POST", format!("/admin/orgs/{org}/oltp/deprovision-writer")),
        ("DELETE", format!("/admin/orgs/{org}/oltp")),
        // The staging branch: its status, and the reset that discards every
        // app's staging data in the org.
        ("GET", format!("/admin/orgs/{org}/oltp/branches/staging")),
        (
            "POST",
            format!("/admin/orgs/{org}/oltp/branches/staging/reset"),
        ),
        // The confinement audit and a writer's rotation.
        ("POST", format!("/admin/orgs/{org}/oltp/audit")),
        (
            "POST",
            format!("/admin/orgs/{org}/oltp/roles/app:probe/rotate"),
        ),
        // Applying the workspace's schema migrations.
        ("POST", format!("/admin/orgs/{org}/oltp/apply")),
        // Airhouse rides the same mount and would 404 the same way.
        ("GET", "/admin/airhouse".to_string()),
        (
            "POST",
            format!("/admin/workspaces/{org}/airhouse/provision"),
        ),
        (
            "POST",
            format!("/admin/workspaces/{org}/airhouse/rotate-sa"),
        ),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(&path)
            .body(Body::empty())
            .unwrap();
        let resp = real_router.clone().oneshot(req).await.unwrap();
        assert_ne!(
            resp.status(),
            StatusCode::NOT_FOUND,
            "{method} {path} must be mounted by the section — a 404 here means the \
             merge is missing or the route carries its own /admin prefix"
        );
    }

    // Control: the doubled-prefix shape must NOT match, or the assertions
    // above would pass for the very bug they exist to catch.
    let doubled = Request::builder()
        .uri(format!("/admin/admin/orgs/{org}/oltp").as_str())
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        real_router.oneshot(doubled).await.unwrap().status(),
        StatusCode::NOT_FOUND,
        "the /admin/admin/... shape must not be mounted"
    );
}

/// The Airhouse admin routes, driven through the section's real router.
///
/// A 404 on a real path means the route is not mounted; the bogus sibling
/// below stays 404 as the control.
#[tokio::test]
async fn airhouse_admin_routes_are_mounted_on_the_real_router() {
    let real_router = admin_tree();
    let ws = "3c6e0b8a-9c15-224a-8236-000000000001";

    for (method, path) in [
        ("GET", "/admin/airhouse".to_string()),
        ("GET", "/admin/airhouse/stats".to_string()),
        ("GET", "/admin/airhouse/monitor".to_string()),
        ("GET", "/admin/airhouse/monitor/tenants".to_string()),
        (
            "GET",
            "/admin/airhouse/monitor/tenants/pokehouse".to_string(),
        ),
        ("GET", "/admin/airhouse/monitor/activity".to_string()),
        ("GET", "/admin/airhouse/monitor/pods".to_string()),
        ("GET", "/admin/airhouse/monitor/maintenance".to_string()),
        ("POST", format!("/admin/workspaces/{ws}/airhouse/provision")),
        ("POST", format!("/admin/workspaces/{ws}/airhouse/rotate-sa")),
        ("POST", "/admin/airhouse/activity/q-1/cancel".to_string()),
        ("GET", format!("/admin/workspaces/{ws}/airhouse/limits")),
        (
            "GET",
            format!("/admin/workspaces/{ws}/airhouse/maintenance"),
        ),
        (
            "PUT",
            format!("/admin/workspaces/{ws}/airhouse/maintenance"),
        ),
        (
            "POST",
            format!("/admin/workspaces/{ws}/airhouse/maintenance/run"),
        ),
        ("PUT", format!("/admin/workspaces/{ws}/airhouse/limits")),
        (
            "GET",
            format!("/admin/workspaces/{ws}/airhouse/diagnostics"),
        ),
        (
            "POST",
            format!("/admin/workspaces/{ws}/airhouse/diagnostics"),
        ),
        (
            "DELETE",
            format!("/admin/workspaces/{ws}/airhouse/diagnostics"),
        ),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(&path)
            .body(Body::empty())
            .unwrap();
        let resp = real_router.clone().oneshot(req).await.unwrap();
        assert_ne!(
            resp.status(),
            StatusCode::NOT_FOUND,
            "{method} {path} is not mounted"
        );
    }

    // The control: an unmounted sibling must still 404, or the assertions
    // above would pass for the very bug they exist to catch.
    let bogus = Request::builder()
        .uri("/admin/airhouse/not-a-route")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        real_router.oneshot(bogus).await.unwrap().status(),
        StatusCode::NOT_FOUND,
        "an unmounted path must 404, otherwise this test proves nothing"
    );
}

/// Each section names the capability `admin::router` gave it in `oxy-app`,
/// and `oxy-app` applies the guard for the capability a section names
/// (`admin::extracted_sections`, tested there). A different capability would
/// silently widen or narrow who reaches the console — an App Operator must not
/// provision a billable database — so both are pinned, each on its own routes.
#[test]
fn the_data_plane_sections_take_their_own_capabilities() {
    use oxy_authz::Action;
    let sections = oxy_api_data_plane::admin_sections();
    for capability in [Action::PlatformOltp, Action::PlatformAirhouse] {
        let found: Vec<_> = sections
            .iter()
            .filter(|s| s.capability == capability)
            .collect();
        assert_eq!(found.len(), 1, "sections behind {capability:?}");
        assert!(found[0].decls.is_empty(), "{capability:?} declares nothing");
    }
}

/// The cancel route answers nobody who has not signed in. Every extractor of
/// the handler sits before its body, so no pod is called and nothing is
/// audited: the answer is the authentication extractor's, never a 200 or a
/// 404, which would mean the route is open or unmounted.
#[tokio::test]
async fn cancel_refuses_a_caller_who_is_not_signed_in() {
    let req = Request::builder()
        .method("POST")
        .uri("/admin/airhouse/activity/q-1/cancel")
        .header("content-type", "application/json")
        .body(Body::from(
            r#"{"tenant":"pokehouse","pod":"10.0.0.7:8080"}"#,
        ))
        .unwrap();
    let resp = admin_tree().oneshot(req).await.unwrap();
    assert!(
        matches!(
            resp.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ),
        "an anonymous cancel must be refused, got {}",
        resp.status()
    );
}

/// A GET to the cancel path is not the cancel: only POST is routed.
#[tokio::test]
async fn cancel_is_a_post_only_route() {
    let req = Request::builder()
        .method("GET")
        .uri("/admin/airhouse/activity/q-1/cancel")
        .body(Body::empty())
        .unwrap();
    let resp = admin_tree().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::METHOD_NOT_ALLOWED);
}

const LIMITS_WS: &str = "3c6e0b8a-9c15-224a-8236-000000000001";

/// Neither limits route answers a caller who has not signed in. The actor
/// extractor sits before the body, so the engine is never asked and nothing is
/// audited: the answer is authentication's, never a 200 or a 404, which would
/// mean the route is open or unmounted.
#[tokio::test]
async fn limits_refuse_a_caller_who_is_not_signed_in() {
    for (method, body) in [
        ("GET", Body::empty()),
        ("PUT", Body::from(r#"{"max_concurrent_queries":1}"#)),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(format!("/admin/workspaces/{LIMITS_WS}/airhouse/limits"))
            .header("content-type", "application/json")
            .body(body)
            .unwrap();
        let resp = admin_tree().oneshot(req).await.unwrap();
        assert!(
            matches!(
                resp.status(),
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            ),
            "an anonymous {method} must be refused, got {}",
            resp.status()
        );
    }
}

/// Only GET and PUT are routed to limits: a POST, PATCH or DELETE is not a
/// change of limits.
#[tokio::test]
async fn limits_answer_405_to_any_other_method() {
    for method in ["POST", "PATCH", "DELETE"] {
        let req = Request::builder()
            .method(method)
            .uri(format!("/admin/workspaces/{LIMITS_WS}/airhouse/limits"))
            .body(Body::empty())
            .unwrap();
        let resp = admin_tree().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::METHOD_NOT_ALLOWED, "{method}");
    }
}

/// No diagnosis route answers a caller who has not signed in: the actor extractor
/// sits before the engine is asked and before anything is audited. The answer is
/// authentication's, never a 200 or a 404, which would mean the route is open or
/// unmounted.
#[tokio::test]
async fn diagnostics_refuse_a_caller_who_is_not_signed_in() {
    for method in ["GET", "POST", "DELETE"] {
        let req = Request::builder()
            .method(method)
            .uri(format!(
                "/admin/workspaces/{LIMITS_WS}/airhouse/diagnostics"
            ))
            .header("content-type", "application/json")
            .body(Body::from(r#"{"minutes":5}"#))
            .unwrap();
        let resp = admin_tree().oneshot(req).await.unwrap();
        assert!(
            matches!(
                resp.status(),
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            ),
            "an anonymous {method} must be refused, got {}",
            resp.status()
        );
    }
}

/// Only GET, POST and DELETE are routed: a PUT or PATCH is not a diagnosis switch.
#[tokio::test]
async fn diagnostics_answer_405_to_any_other_method() {
    for method in ["PUT", "PATCH"] {
        let req = Request::builder()
            .method(method)
            .uri(format!(
                "/admin/workspaces/{LIMITS_WS}/airhouse/diagnostics"
            ))
            .body(Body::empty())
            .unwrap();
        let resp = admin_tree().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::METHOD_NOT_ALLOWED, "{method}");
    }
}
