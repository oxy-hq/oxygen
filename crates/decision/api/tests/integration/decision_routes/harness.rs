//! The decision-run routes on a router of their own, over a fresh database: the
//! decision_lifecycle world with its revision promoted, its app published, and the
//! zero-config guest (what `BuiltInAuthenticator` falls back to when no auth method is
//! configured) as an org Member, so a request with no credential passes the custom-app gate
//! and reaches runs only through the app. An Owner may publish, so sees every run:
//! [`set_guest_role`] makes it one.

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::routing::{get, post, put};
use chrono::Utc;
use entity::{apps, org_members, org_members::OrgRole, workspaces};
use migration::MigratorTrait;
use oxy_api_decision::api::decision_backtest_series::{
    read_decision_backtest_series, start_decision_backtest_series,
};
use oxy_api_decision::api::decision_comparison::{
    read_decision_comparison, start_decision_comparison,
};
use oxy_api_decision::api::decision_live::put_decision_live_parameters;
use oxy_api_decision::api::decision_run::{
    cancel_decision_run, list_decision_runs, poll_decision_run, read_decision_detail,
    start_decision_run, trace_decision_search,
};
use oxy_authn::user::{LOCAL_GUEST_EMAIL, UserService};
use oxy_authz::Identity;
use oxy_surface_core::decision_ports::DecisionPorts;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait,
    IntoActiveModel, QueryFilter,
};
use serde_json::Value;
use tower::ServiceExt;
use uuid::Uuid;

use crate::common::{Schema, test_db_with};
use crate::decision_lifecycle::seed::{self, World};

pub(super) async fn setup() -> (DatabaseConnection, World) {
    let db = test_db_with(Schema::Central).await;
    // SAFETY: nextest runs each test in its own process, before anything reads these.
    unsafe {
        for var in [
            "AIRHOUSE_BASE_URL",
            "AIRHOUSE_ADMIN_TOKEN",
            "AIRHOUSE_WIRE_HOST",
            "AIRHOUSE_WIRE_PORT",
        ] {
            std::env::remove_var(var);
        }
    }
    oxy_authn::built_in::set_auth_configured(false);
    // `Schema::Central` leaves `agentic_runs` a stub: the orchestrator owns a second
    // migrator, and the start route registers the run's `agentic_runs` twin.
    agentic_runtime::migration::RuntimeMigrator::up(&db, None)
        .await
        .expect("run orchestrator migrations");
    let w = seed::world(&db).await;
    let mut ws = workspaces::Entity::find_by_id(w.workspace)
        .one(&db)
        .await
        .unwrap()
        .unwrap()
        .into_active_model();
    ws.current_revision_id = Set(Some(w.revision));
    ws.update(&db).await.expect("promote the revision");
    set_published(&db, &w, true).await;
    guest_member(&db, w.org).await;
    (db, w)
}

/// Publish or unpublish the app: an unpublished app is out of a customer's reach.
pub(super) async fn set_published(db: &DatabaseConnection, w: &World, published: bool) {
    let mut app = apps::Entity::find_by_id(w.app)
        .one(db)
        .await
        .unwrap()
        .unwrap()
        .into_active_model();
    app.published_at = Set(published.then(|| Utc::now().fixed_offset()));
    app.update(db).await.expect("publish the app");
}

async fn guest_member(db: &DatabaseConnection, org: Uuid) {
    let guest = UserService::get_or_create_user(
        oxy_platform::db::establish_connection,
        &Identity {
            user_id: None,
            email: LOCAL_GUEST_EMAIL.to_string(),
            name: Some("Local User".to_string()),
            picture: None,
        },
    )
    .await
    .expect("guest user");
    let now = Utc::now().fixed_offset();
    org_members::ActiveModel {
        id: Set(Uuid::new_v4()),
        org_id: Set(org),
        user_id: Set(guest.id),
        role: Set(OrgRole::Member),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(db)
    .await
    .expect("guest membership");
}

/// Give the guest `role` in the world's org.
pub(super) async fn set_guest_role(db: &DatabaseConnection, w: &World, role: OrgRole) {
    let row = org_members::Entity::find()
        .filter(org_members::Column::OrgId.eq(w.org))
        .one(db)
        .await
        .unwrap()
        .expect("the guest's membership");
    let mut row = row.into_active_model();
    row.role = Set(role);
    row.update(db).await.expect("set the guest's role");
}

/// The guest joins `workspace`'s org with its role in `w`'s, so it passes that workspace's
/// gate too: what a member of two orgs can reach, each holding its one workspace.
pub(super) async fn guest_joins(db: &DatabaseConnection, w: &World, workspace: Uuid) {
    let own = org_members::Entity::find()
        .filter(org_members::Column::OrgId.eq(w.org))
        .one(db)
        .await
        .unwrap()
        .expect("the guest's membership");
    let org = workspaces::Entity::find_by_id(workspace)
        .one(db)
        .await
        .unwrap()
        .and_then(|ws| ws.org_id)
        .expect("the workspace's org");
    let now = Utc::now().fixed_offset();
    org_members::ActiveModel {
        id: Set(Uuid::new_v4()),
        org_id: Set(org),
        user_id: Set(own.user_id),
        role: Set(own.role),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(db)
    .await
    .expect("the guest joins the other org");
}

/// The guest's user id, to give it a position in the world's org.
pub(super) async fn guest_id(db: &DatabaseConnection, w: &World) -> Uuid {
    org_members::Entity::find()
        .filter(org_members::Column::OrgId.eq(w.org))
        .one(db)
        .await
        .unwrap()
        .expect("the guest's membership")
        .user_id
}

fn router(ports: DecisionPorts) -> Router {
    Router::new()
        .route(
            "/projects/{project_id}/decisions/{name}/runs",
            post(start_decision_run),
        )
        .route(
            "/projects/{project_id}/decisions/runs",
            get(list_decision_runs),
        )
        .route(
            "/projects/{project_id}/decisions/runs/{run_id}",
            get(poll_decision_run),
        )
        .route(
            "/projects/{project_id}/decisions/runs/{run_id}/cancel",
            post(cancel_decision_run),
        )
        .route(
            "/projects/{project_id}/decisions/runs/{run_id}/detail",
            get(read_decision_detail),
        )
        .route(
            "/projects/{project_id}/decisions/runs/{run_id}/search",
            get(trace_decision_search),
        )
        .route(
            "/projects/{project_id}/decisions/{name}/backtests",
            post(start_decision_backtest_series),
        )
        .route(
            "/projects/{project_id}/decisions/backtests/{series_id}",
            get(read_decision_backtest_series),
        )
        .route(
            "/projects/{project_id}/decisions/{name}/comparisons",
            post(start_decision_comparison),
        )
        .route(
            "/projects/{project_id}/decisions/comparisons/{comparison_id}",
            get(read_decision_comparison),
        )
        .route(
            "/projects/{project_id}/decisions/{name}/live-parameters",
            put(put_decision_live_parameters),
        )
        .layer(axum::Extension(ports))
}

/// One request; the status and the JSON body (`Null` when there is none).
pub(super) async fn call(method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    call_with(crate::no_runtime::ports(), method, uri, body).await
}

/// [`call`] over `ports`.
pub(super) async fn call_with(
    ports: DecisionPorts,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(match body {
            Some(b) => Body::from(serde_json::to_vec(&b).unwrap()),
            None => Body::empty(),
        })
        .unwrap();
    let resp = router(ports).oneshot(req).await.expect("oneshot");
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

/// `POST …/decisions/{name}/runs`.
pub(super) async fn start(w: &World, name: &str, body: Value) -> (StatusCode, Value) {
    let uri = format!("/projects/{}/decisions/{name}/runs", w.workspace);
    call(Method::POST, &uri, Some(body)).await
}

/// Start a run that must be accepted; its id.
pub(super) async fn started(w: &World, body: Value) -> Uuid {
    let (status, json) = start(w, seed::DECISION, body).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    json["run_id"].as_str().unwrap().parse().unwrap()
}

pub(super) async fn poll(w: &World, run_id: Uuid) -> (StatusCode, Value) {
    let uri = format!("/projects/{}/decisions/runs/{run_id}", w.workspace);
    call(Method::GET, &uri, None).await
}

pub(super) async fn cancel(w: &World, run_id: Uuid) -> (StatusCode, Value) {
    let uri = format!("/projects/{}/decisions/runs/{run_id}/cancel", w.workspace);
    call(Method::POST, &uri, None).await
}

pub(super) async fn detail(w: &World, run_id: Uuid, query: &str) -> (StatusCode, Value) {
    let uri = format!(
        "/projects/{}/decisions/runs/{run_id}/detail?{query}",
        w.workspace
    );
    call(Method::GET, &uri, None).await
}

/// `GET …/decisions/runs/{run_id}/search`.
pub(super) async fn search(w: &World, run_id: Uuid) -> (StatusCode, Value) {
    let uri = format!("/projects/{}/decisions/runs/{run_id}/search", w.workspace);
    call(Method::GET, &uri, None).await
}

/// `GET …/decisions/runs?{query}`.
pub(super) async fn list(w: &World, query: &str) -> (StatusCode, Value) {
    let uri = format!("/projects/{}/decisions/runs?{query}", w.workspace);
    call(Method::GET, &uri, None).await
}
