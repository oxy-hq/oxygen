//! Decision builds (`oxyc decision publish` / `promote`) change the code production runs,
//! so they are served on the authenticated API tree, never the custom-app data plane an
//! app bundle reaches with its session cookie, and every publish and promote is audited
//! (review F11).

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::harness::{set_guest_role, setup};
use crate::decision_lifecycle::seed;

fn state() -> oxy_app_core::AppState {
    oxy_app_core::app_state::bare_app_state(oxy_app_core::app_state::BareAppStateParts {
        authz: oxy_server_authz::enforcer(),
        compile_host: oxy_compile_runtime::reconcile::enqueue::compile_host(),
        compile_dispatcher: crate::no_compiles::factory(),
        monitoring: crate::no_monitoring::adapters(),
        compiled_revisions: oxy_app_core::app_state::compiled_revisions(),
        workspace_opener: crate::workspace_ports::workspace_opener(),
        local_duckdb: crate::workspace_ports::local_duckdb(),
        feature_flags: crate::workspace_ports::feature_flags(),
        tenancy: crate::workspace_ports::tenancy_membership(),
        metric_usage: crate::workspace_ports::metric_usage(),
        platform_db: crate::workspace_ports::platform_db(),
    })
}

async fn send(router: Router, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    let resp = router.oneshot(req).await.expect("oneshot");
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn publish_body() -> Value {
    json!({
        "v": 1,
        "module": "export function policy() { return {}; }",
        "file_sha256": "0".repeat(64),
        "build_id": "audited-build",
    })
}

/// The custom-app data plane passes a same-origin request with no credential of its own
/// (here the zero-config guest, an Owner, who may publish). It must not reach publish or
/// promote at all.
#[tokio::test(flavor = "multi_thread")]
async fn decision_builds_are_not_served_on_the_custom_app_data_plane() {
    let (db, w) = setup().await;
    set_guest_role(&db, &w, entity::org_members::OrgRole::Owner).await;
    let public =
        || oxy_api_decision::public_routes(&crate::no_runtime::ports()).with_state(state());
    let base = format!("/projects/{}/decisions/{}", w.workspace, seed::DECISION);
    for (path, body) in [
        (format!("{base}/builds"), publish_body()),
        (format!("{base}/promote"), json!({ "v": 1 })),
    ] {
        let (status, json) = send(public(), Method::POST, &path, body).await;
        assert!(
            matches!(
                status,
                StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
            ),
            "{path} answered {status} on the data plane: {json}"
        );
    }
}

/// The authenticated tree, as the server's auth stack leaves a request: the signed-in user
/// attached with its principal (`oxy_auth::attach_user`).
fn api(user: oxy_auth::types::AuthenticatedUser) -> Router {
    oxy_api_decision::routes(&crate::no_runtime::ports())
        .with_state(state())
        .layer(axum::middleware::map_request(
            move |mut req: axum::extract::Request| {
                let user = user.clone();
                async move {
                    oxy_auth::attach_user(req.extensions_mut(), user, None);
                    req
                }
            },
        ))
}

async fn guest(db: &sea_orm::DatabaseConnection) -> oxy_auth::types::AuthenticatedUser {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let model = entity::users::Entity::find()
        .filter(entity::users::Column::Email.eq(oxy_auth::user::LOCAL_GUEST_EMAIL))
        .one(db)
        .await
        .unwrap()
        .expect("the guest");
    oxy_auth::types::AuthenticatedUser::from(model)
}

async fn audited(
    db: &sea_orm::DatabaseConnection,
    action: &str,
) -> Vec<entity::audit_events::Model> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    entity::audit_events::Entity::find()
        .filter(entity::audit_events::Column::Action.eq(action))
        .all(db)
        .await
        .unwrap()
}

/// Publish and promote, by a signed-in caller who may publish, each write an audit row
/// naming the actor, the decision, the build and the environment.
#[tokio::test(flavor = "multi_thread")]
async fn decision_build_publish_and_promote_are_audited() {
    let (db, w) = setup().await;
    set_guest_role(&db, &w, entity::org_members::OrgRole::Owner).await;
    let owner = guest(&db).await;
    let base = format!("/projects/{}/decisions/{}", w.workspace, seed::DECISION);

    let (status, json) = send(
        api(owner.clone()),
        Method::POST,
        &format!("{base}/builds"),
        publish_body(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let published = audited(&db, "decision.build.published").await;
    assert_eq!(published.len(), 1, "one row per publish");
    let row = &published[0];
    assert_eq!(row.actor_user_id, Some(owner.id));
    assert_eq!(row.org_id, Some(w.org));
    assert_eq!(row.metadata["build"], "audited-build", "{:?}", row.metadata);
    assert_eq!(row.metadata["environment"], "staging");

    let (status, json) = send(
        api(owner.clone()),
        Method::POST,
        &format!("{base}/promote"),
        json!({ "v": 1, "build_id": "audited-build" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let promoted = audited(&db, "decision.build.promoted").await;
    assert_eq!(promoted.len(), 1, "one row per promote");
    assert_eq!(promoted[0].metadata["environment"], "production");
}

/// With no signed-in user (the auth stack let nothing through), the routes refuse.
#[tokio::test(flavor = "multi_thread")]
async fn decision_builds_refuse_a_request_with_no_signed_in_user() {
    let (_db, w) = setup().await;
    let router = oxy_api_decision::routes(&crate::no_runtime::ports()).with_state(state());
    let path = format!(
        "/projects/{}/decisions/{}/builds",
        w.workspace,
        seed::DECISION
    );
    let (status, _) = send(router, Method::POST, &path, publish_body()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
