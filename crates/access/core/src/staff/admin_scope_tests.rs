use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::get;
use tower::ServiceExt;
use uuid::Uuid;

use super::*;
use crate::platform_db::test_support::no_database;

fn org(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

#[test]
fn from_scope_maps_the_model_answer() {
    assert!(AdminScope::from_scope(Some(&Scope::All)).is_unbounded());
    let bounded = AdminScope::from_scope(Some(&Scope::Orgs(vec![org(1)])));
    assert_eq!(bounded.orgs(), Some(&[org(1)][..]));
    // No standing reaches nothing; it is never unbounded.
    let none = AdminScope::from_scope(None);
    assert_eq!(none.orgs(), Some(&[][..]));
    assert_eq!(none.require(org(1)), Err(StatusCode::NOT_FOUND));
}

#[test]
fn require_answers_404_outside_the_grant() {
    let scope = AdminScope::bounded(vec![org(1)]);
    assert_eq!(scope.require(org(1)), Ok(()));
    assert_eq!(scope.require(org(2)), Err(StatusCode::NOT_FOUND));
    assert_eq!(AdminScope::unbounded().require(org(2)), Ok(()));
}

#[test]
fn an_org_less_row_is_platform_level() {
    let bounded = AdminScope::bounded(vec![org(1)]);
    assert_eq!(bounded.require_opt(None), Err(StatusCode::NOT_FOUND));
    assert_eq!(bounded.require_platform(), Err(StatusCode::NOT_FOUND));
    assert_eq!(AdminScope::unbounded().require_opt(None), Ok(()));
    assert_eq!(AdminScope::unbounded().require_platform(), Ok(()));
}

#[test]
fn sql_clause_binds_the_org_set_once() {
    let mut values = vec![sea_orm::Value::from(7_i64)];
    let clause = AdminScope::bounded(vec![org(1), org(2)]).sql_clause("w.org_id", &mut values);
    assert_eq!(clause, " AND w.org_id = ANY($2)");
    assert_eq!(values.len(), 2);

    let mut values = Vec::new();
    assert_eq!(
        AdminScope::unbounded().sql_clause("w.org_id", &mut values),
        ""
    );
    assert!(values.is_empty());
}

#[test]
fn an_unreadable_grant_inserts_nothing_except_for_the_owner() {
    let mut extensions = Extensions::new();
    AdminScope::insert_from_facts(&mut extensions, None, false);
    assert!(extensions.get::<AdminScope>().is_none());
    assert_eq!(
        from_extensions(&extensions),
        Err(StatusCode::INTERNAL_SERVER_ERROR)
    );

    AdminScope::insert_from_facts(&mut extensions, None, true);
    assert_eq!(from_extensions(&extensions), Ok(AdminScope::unbounded()));
}

/// A router with the fence over `/orgs/{org_id}`, `/workspaces/{workspace_id}` and a
/// platform-wide route, and `scope` recorded the way the door records it.
fn fenced(scope: Option<AdminScope>) -> Router {
    let record = move |mut request: Request<Body>, next: Next| {
        let scope = scope.clone();
        async move {
            if let Some(scope) = scope {
                request.extensions_mut().insert(scope);
            }
            Ok::<Response, StatusCode>(next.run(request).await)
        }
    };
    let platform_wide = Router::new()
        .route("/flags", get(|| async { "ok" }))
        .route_layer(middleware::from_fn(require_unbounded));
    Router::new()
        .route("/orgs/{org_id}", get(|| async { "ok" }))
        .route("/workspaces/{workspace_id}", get(|| async { "ok" }))
        .route("/list", get(|| async { "ok" }))
        .merge(platform_wide)
        .route_layer(middleware::from_fn_with_state(
            no_database(),
            fence_path_ids,
        ))
        .layer(middleware::from_fn(record))
}

async fn status(router: Router, path: &str) -> StatusCode {
    router
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn the_fence_refuses_an_org_outside_the_grant_before_the_handler() {
    let scope = Some(AdminScope::bounded(vec![org(1)]));
    assert_eq!(
        status(fenced(scope.clone()), &format!("/orgs/{}", org(1))).await,
        StatusCode::OK
    );
    assert_eq!(
        status(fenced(scope.clone()), &format!("/orgs/{}", org(2))).await,
        StatusCode::NOT_FOUND
    );
    // A path naming no tenant is the handler's to narrow.
    assert_eq!(status(fenced(scope), "/list").await, StatusCode::OK);
}

#[tokio::test]
async fn an_unbounded_grant_passes_without_reading_the_database() {
    // The platform database is down in this router: a read would answer 500.
    let scope = Some(AdminScope::unbounded());
    assert_eq!(
        status(fenced(scope.clone()), &format!("/orgs/{}", org(2))).await,
        StatusCode::OK
    );
    assert_eq!(
        status(fenced(scope), &format!("/workspaces/{}", org(9))).await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_bounded_workspace_lookup_that_fails_refuses() {
    let scope = Some(AdminScope::bounded(vec![org(1)]));
    assert_eq!(
        status(fenced(scope), &format!("/workspaces/{}", org(9))).await,
        StatusCode::INTERNAL_SERVER_ERROR
    );
}

#[tokio::test]
async fn an_unparseable_id_is_left_to_the_handler() {
    let scope = Some(AdminScope::bounded(vec![org(1)]));
    assert_eq!(
        status(fenced(scope), "/orgs/not-a-uuid").await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn no_recorded_scope_refuses_with_500() {
    assert_eq!(
        status(fenced(None), &format!("/orgs/{}", org(1))).await,
        StatusCode::INTERNAL_SERVER_ERROR
    );
}

#[tokio::test]
async fn a_platform_wide_section_is_closed_to_bounded_grants() {
    assert_eq!(
        status(fenced(Some(AdminScope::bounded(vec![org(1)]))), "/flags").await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        status(fenced(Some(AdminScope::unbounded())), "/flags").await,
        StatusCode::OK
    );
}
