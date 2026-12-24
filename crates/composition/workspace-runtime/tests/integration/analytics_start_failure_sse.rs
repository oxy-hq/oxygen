//! Every way a start can fail before the orchestrator loop begins still ends
//! the client's stream with a terminal event, through the driver ports.
//!
//! `agentic-http` starts and resumes chats through `AnalyticsRuns` (depth
//! agentic-4, B5) instead of `PipelineBuilder`. These drive the real routers
//! over the real `PipelineDrivers` and a fresh database, one case per kind of
//! failure the port returns before a run is being driven:
//!
//! - **no row** (the agent is missing, or could not be read right now): the
//!   start's own answer is the end — `400` or a retryable `503` — and no run
//!   exists, so there is no stream to leave hanging;
//! - **a row, then a failure** (a one-call agent with no model to call): the
//!   start answers `400`, marks its run failed, and `GET /runs/{id}/events`
//!   ends with `error`;
//! - **a run that cannot be built** (the agent's database has no connector):
//!   the start succeeds, and the stream itself ends with `error`;
//! - **a dropped start** (the request's future goes mid-start): the start ran
//!   in that future, so its guard marks the run failed and the stream ends
//!   with `error`;
//! - **a failed resume** (an answer to a run whose agent cannot be rebuilt):
//!   the run goes from `running` back to `failed`, and the stream ends with
//!   `error`;
//! - **an automation or airway start the port refuses**: nothing is seeded, so
//!   there is no run to stream.
//!
//! Modeled on `agentic-pipeline`'s `starting_run_recovery_test`, one layer up.
//! Database-backed through [`crate::common::fresh_db`].

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agentic_automation::WorkspaceReadError;
use agentic_pipeline::drivers::PipelineDrivers;
use agentic_pipeline::platform::{PlatformContext, ProjectContext};
use agentic_runtime::crud;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::{Extension, Router};
use oxy_authz::AuthenticatedUser;
use oxy_workspace_runtime::thread_owner::OxyThreadOwnerLookup;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use uuid::Uuid;

use crate::analytics_run_thread_access::{seed_user, seed_workspace};

/// How long any one request, stream or wait may take before the test fails
/// instead of hanging.
const PATIENCE: Duration = Duration::from_secs(30);

/// What the workspace answers for the agent the run names.
#[derive(Clone, Copy)]
enum Agent {
    /// Not in the workspace.
    Missing,
    /// The workspace could not look right now (not compiled yet).
    Unavailable,
    /// Defined, on a database no connector serves: the start succeeds, and
    /// its run ends in an error.
    OnAMissingDatabase,
    /// A one-call agent, in a workspace with no model: the start fails after
    /// it inserted its run.
    WithNoModel,
}

/// Workspace `workspace_id`. When `held` is set, the start's connector lookup
/// (its step after the insert) tells `held.0` and waits for `held.1`.
struct Platform {
    workspace_id: Uuid,
    agent: Agent,
    held: Option<(Arc<Notify>, Arc<Notify>)>,
}

#[async_trait::async_trait]
impl ProjectContext for Platform {
    async fn resolve_connector(&self, _db: &str) -> Option<agentic_connector::ConnectorConfig> {
        if let Some((reached, gate)) = &self.held {
            reached.notify_one();
            gate.notified().await;
        }
        None
    }
    async fn resolve_agent(&self, agent_id: &str) -> Result<Option<String>, WorkspaceReadError> {
        match self.agent {
            Agent::Missing => Err(WorkspaceReadError::Missing(format!("no agent {agent_id}"))),
            Agent::Unavailable => Err(WorkspaceReadError::Unavailable("not compiled yet".into())),
            Agent::OnAMissingDatabase => Ok(Some("databases:\n  - warehouse\n".into())),
            Agent::WithNoModel => Ok(Some("instructions: Say it in one sentence.\n".into())),
        }
    }
    async fn resolve_model(
        &self,
        _model_ref: Option<&str>,
        _explicit: bool,
    ) -> Option<agentic_core::llm::ResolvedModelInfo> {
        None
    }
    async fn resolve_secret(&self, _var: &str) -> Option<String> {
        None
    }
    fn workspace_id(&self) -> Uuid {
        self.workspace_id
    }
}

#[async_trait::async_trait]
impl agentic_pipeline::platform::ConnectorProvider for Platform {
    async fn get_connector(
        &self,
        name: &str,
    ) -> Result<Arc<dyn agentic_connector::DatabaseConnector>, String> {
        Err(format!("no connector {name}"))
    }
}

impl agentic_pipeline::platform::SemanticWorkspace for Platform {
    /// No rollup tier: a test host runs no rebuild worker.
    fn rollup_manifests(&self) -> Option<std::sync::Arc<dyn agentic_automation::RollupManifests>> {
        None
    }

    fn database_configs(&self) -> Vec<oxy_airlayer_compat::DatabaseConfig> {
        vec![]
    }
}

#[async_trait::async_trait]
impl agentic_pipeline::platform::WorkspaceHost for Platform {
    fn workspace_path(&self) -> Option<&Path> {
        None
    }
    async fn get_integration(
        &self,
        name: &str,
    ) -> Result<agentic_core::workspace_host::IntegrationConfig, String> {
        Err(format!("no integration {name}"))
    }
    async fn list_automation_files(&self) -> Result<Vec<PathBuf>, String> {
        Ok(vec![])
    }
    async fn resolve_automation_yaml(&self, _r: &str) -> Result<String, WorkspaceReadError> {
        Err("unused".into())
    }
}

/// The three agentic routers as `user` reaches them in `platform`'s
/// workspace, over the drivers `oxy-server` would build for the same state.
fn routers_as(db: &DatabaseConnection, platform: Platform, user: &AuthenticatedUser) -> Router {
    let state = Arc::new(agentic_pipeline::state::new_agentic_state(
        CancellationToken::new(),
        db.clone(),
        Arc::new(OxyThreadOwnerLookup::new(db.clone())),
        agentic_runtime::state::RunObservers::none(),
    ));
    let drivers = PipelineDrivers::over(&state);
    let platform: Arc<dyn PlatformContext> = Arc::new(platform);
    Router::new()
        .nest(
            "/analytics",
            agentic_http::router(state.clone(), drivers.clone()),
        )
        .nest(
            "/agentic-automations",
            agentic_http::automation_router(state.clone(), drivers.clone()),
        )
        .nest(
            "/agentic-airway",
            agentic_http::airway_router(state, drivers),
        )
        .layer(Extension(platform))
        .layer(Extension(oxy_authn::request_principal(&user, None)))
        .layer(Extension(user.clone()))
}

fn post(uri: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn start_request() -> Request<Body> {
    post(
        "/analytics/runs",
        json!({ "agent_id": "agents/a.agentic.yml", "question": "Which stores sell the most?" }),
    )
}

/// A request's status and body, read to its end within [`PATIENCE`].
async fn send(router: &Router, request: Request<Body>) -> (StatusCode, String) {
    let response = tokio::time::timeout(PATIENCE, router.clone().oneshot(request))
        .await
        .expect("the route answered")
        .expect("oneshot");
    let status = response.status();
    let bytes = tokio::time::timeout(
        PATIENCE,
        axum::body::to_bytes(response.into_body(), 1 << 20),
    )
    .await
    .expect("the body ended: a stream that never closes is the hang this guards")
    .unwrap_or_default();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// `run_id`'s event stream, read to its end: a stream that is still open
/// after [`PATIENCE`] fails the test.
async fn stream_of(router: &Router, run_id: &str) -> (StatusCode, String) {
    let request = Request::builder()
        .uri(format!("/analytics/runs/{run_id}/events"))
        .body(Body::empty())
        .unwrap();
    send(router, request).await
}

/// The SSE events in `body`, in order: each one's name and its data.
fn events(body: &str) -> Vec<(String, String)> {
    body.split("\n\n")
        .filter_map(|block| {
            let field = |name: &str| {
                block
                    .lines()
                    .find_map(|line| line.strip_prefix(name))
                    .map(|v| v.trim().to_string())
            };
            Some((field("event:")?, field("data:").unwrap_or_default()))
        })
        .collect()
}

/// Asserts the stream of `run_id` ended on a terminal `error` whose message is
/// `cause`.
async fn assert_stream_ends_in_error(router: &Router, run_id: &str, cause: &str) {
    let (status, body) = stream_of(router, run_id).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (name, data) = events(&body)
        .pop()
        .unwrap_or_else(|| panic!("the stream carried no event: {body}"));
    assert_eq!(
        name, "error",
        "the stream must end on a terminal error: {body}"
    );
    let data: Value = serde_json::from_str(&data).expect("the error's data is JSON");
    assert_eq!(data["message"], cause, "{body}");
}

async fn runs_in(db: &DatabaseConnection, workspace: Uuid) -> Vec<String> {
    db.query_all_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT id FROM agentic_runs WHERE workspace_id = $1",
        [workspace.into()],
    ))
    .await
    .expect("runs in the workspace")
    .into_iter()
    .map(|row| row.try_get("", "id").expect("id"))
    .collect()
}

fn run_id_in(body: &str) -> Option<String> {
    let body: Value = serde_json::from_str(body).ok()?;
    body.get("run_id")?.as_str().map(str::to_string)
}

async fn fixture(tag: &str) -> (DatabaseConnection, Uuid, AuthenticatedUser) {
    let (db, _url) = crate::common::fresh_db(crate::common::Schema::All).await;
    let ws = seed_workspace(&db, tag).await;
    let user = seed_user(&db, &format!("{tag}@acme.test")).await;
    (db, ws, user)
}

/// A start the port refuses before it inserts anything answers for itself —
/// `400`, or `503` when retrying can help — and leaves no run to stream.
#[tokio::test]
async fn a_start_refused_before_its_run_exists_answers_and_leaves_no_run() {
    for (agent, expected) in [
        (Agent::Missing, StatusCode::BAD_REQUEST),
        (Agent::Unavailable, StatusCode::SERVICE_UNAVAILABLE),
    ] {
        let (db, ws, user) = fixture("refused").await;
        let platform = Platform {
            workspace_id: ws,
            agent,
            held: None,
        };
        let router = routers_as(&db, platform, &user);

        let (status, body) = send(&router, start_request()).await;
        assert_eq!(status, expected, "{body}");
        assert!(
            body.contains("\"error\""),
            "the cause is in the body: {body}"
        );
        assert!(runs_in(&db, ws).await.is_empty(), "no run was left: {body}");
        // An id in the answer names no run, so no stream opens on it.
        if let Some(run_id) = run_id_in(&body) {
            let (status, _) = stream_of(&router, &run_id).await;
            assert_eq!(status, StatusCode::NOT_FOUND);
        }
    }
}

/// A start that fails after inserting its run marks it failed, and the
/// stream on that run ends with the failure.
#[tokio::test]
async fn a_start_that_fails_after_its_insert_ends_the_stream_in_error() {
    let (db, ws, user) = fixture("built").await;
    let platform = Platform {
        workspace_id: ws,
        agent: Agent::WithNoModel,
        held: None,
    };
    let router = routers_as(&db, platform, &user);

    let (status, body) = send(&router, start_request()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let run_id = run_id_in(&body).expect("the answer names the failed run");
    let row = crud::get_run(&db, &run_id).await.unwrap().expect("run");
    assert_eq!(row.task_status.as_deref(), Some("failed"));
    let cause = row.error_message.expect("the cause is on the row");
    assert_stream_ends_in_error(&router, &run_id, &cause).await;
}

/// A run that cannot be built is not a failed start: the answer names the run,
/// and its stream ends with the reason.
#[tokio::test]
async fn a_run_whose_database_has_no_connector_ends_the_stream_in_error() {
    let (db, ws, user) = fixture("unbuilt").await;
    let platform = Platform {
        workspace_id: ws,
        agent: Agent::OnAMissingDatabase,
        held: None,
    };
    let router = routers_as(&db, platform, &user);

    let (status, body) = send(&router, start_request()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let run_id = run_id_in(&body).expect("the answer names the run");
    assert_stream_ends_in_error(
        &router,
        &run_id,
        "Oxygen couldn't connect to warehouse. Try again, and check the connection's settings \
         if it keeps failing.",
    )
    .await;
}

/// The start runs in the request's future (`AnalyticsRuns::start` spawns
/// nothing), so a request dropped mid-start — a timeout, a disconnect —
/// drops the start, its guard fails the run, and the stream ends in error.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_dropped_with_its_request_ends_the_stream_in_error() {
    let (db, ws, user) = fixture("dropped").await;
    let (reached, gate) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let platform = Platform {
        workspace_id: ws,
        agent: Agent::OnAMissingDatabase,
        held: Some((reached.clone(), gate)),
    };
    let router = routers_as(&db, platform, &user);

    let request = tokio::spawn(router.clone().oneshot(start_request()));
    tokio::time::timeout(PATIENCE, reached.notified())
        .await
        .expect("the start reached its connector lookup, after its insert");
    let run_id = runs_in(&db, ws)
        .await
        .pop()
        .expect("the start inserted its run");

    // The request goes, and the start with it.
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());

    let deadline = tokio::time::Instant::now() + PATIENCE;
    let row = loop {
        let row = crud::get_run(&db, &run_id).await.unwrap().expect("run");
        if row.task_status.as_deref() != Some("running") || tokio::time::Instant::now() > deadline {
            break row;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(
        (row.task_status.as_deref(), row.error_message.as_deref()),
        (Some("failed"), Some(agentic_pipeline::START_INTERRUPTED)),
        "a dropped start ends its run"
    );
    assert_stream_ends_in_error(&router, &run_id, agentic_pipeline::START_INTERRUPTED).await;
}

/// A resume the port cannot rebuild moves the run it put back to `running` to
/// `failed`, so the stream that was waiting on the question ends in error.
#[tokio::test]
async fn a_resume_that_fails_ends_the_stream_in_error() {
    let (db, ws, user) = fixture("resumed").await;
    let platform = Platform {
        workspace_id: ws,
        agent: Agent::OnAMissingDatabase,
        held: None,
    };
    let router = routers_as(&db, platform, &user);

    // A run parked on a question, whose row records no agent: its resume
    // cannot rebuild the pipeline.
    let run_id = Uuid::new_v4().to_string();
    crud::insert_run(
        &db,
        &run_id,
        "Which stores sell the most?",
        None,
        "analytics",
        Some(json!({})),
        ws,
    )
    .await
    .expect("seed run");
    crud::update_run_suspended(&db, &run_id)
        .await
        .expect("park the run");
    let suspended = agentic_core::human_input::SuspendedRunData {
        from_state: "react".into(),
        original_input: "Which stores sell the most?".into(),
        trace_id: run_id.clone(),
        stage_data: json!({}),
        question: "Which region?".into(),
        suggestions: vec![],
    };
    crud::upsert_suspension(&db, &run_id, "Which region?", &[], &suspended)
        .await
        .expect("seed the question");

    let (status, body) = send(
        &router,
        post(
            &format!("/analytics/runs/{run_id}/answer"),
            json!({ "answer": "West" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let row = crud::get_run(&db, &run_id).await.unwrap().expect("run");
    assert_eq!(row.task_status.as_deref(), Some("failed"), "{body}");
    let cause = row.error_message.expect("the cause is on the row");
    assert_stream_ends_in_error(&router, &run_id, &cause).await;
}

/// An automation or airway start the port refuses seeds nothing: the refusal
/// is the answer, and there is no run whose stream could hang.
#[tokio::test]
async fn an_automation_or_airway_start_the_port_refuses_leaves_no_run() {
    let (db, ws, user) = fixture("seeded").await;
    let platform = Platform {
        workspace_id: ws,
        agent: Agent::Missing,
        held: None,
    };
    let router = routers_as(&db, platform, &user);

    for (uri, request) in [
        ("/agentic-automations/runs", json!({ "workflow_ref": "" })),
        ("/agentic-airway/runs", json!({ "pipeline_ref": " " })),
    ] {
        let (status, body) = send(&router, post(uri, request)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {body}");
        assert!(runs_in(&db, ws).await.is_empty(), "{uri} seeded a run");
    }
}
