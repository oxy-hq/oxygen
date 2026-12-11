//! Shared fixture for the custom-app ask's caller record and its recovery
//! resolver — no tests of its own. Used by `custom_app_agent_ask_caller` and
//! `custom_app_ask_recovery`. `oxy-api-custom-apps`' group's until domain CA3
//! (2026-12-02): it starts the agent piece's ask (`oxy-api-custom-apps-agent`)
//! over `oxy-api-custom-apps`' gate and held-row writer, and a surface may not
//! depend on another, not even for tests (`internal-docs/domain-boundaries.md`
//! S3), so it and the cases that use it are this group's.

use std::sync::Arc;

use agentic_pipeline::platform::PlatformContext;
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::routing::post;
use oxy_api_custom_apps_agent::agent_ask::start_ask_with;
use oxy_custom_apps::gate::CustomAppContext;
use oxy_server::app_state::bare_app_state;
use oxy_server::custom_apps_launcher_door::gates::check_custom_app_gates;
use oxy_workspace_runtime::thread_owner::OxyThreadOwnerLookup;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::custom_app_procedure_run_fixture::{Fixture, driver_platform, fixture_with, send};

pub(crate) const START_ROUTE: &str = "/projects/{project_id}/agents/{agent_id}/asks";

/// One serve replica: the production start handler over state of its own.
pub(crate) fn replica(db: &DatabaseConnection) -> Router {
    let mut state = bare_app_state(oxy_server::app_state::BareAppStateParts {
        authz: oxy_access::enforcer(),
        compile_host: oxy_server::runtime_host::compile_host(),
        compile_dispatcher: crate::no_compiles::factory(),
        monitoring: crate::no_monitoring::adapters(),
        compiled_revisions: oxy_compile_runtime::compiled_revisions(),
        workspace_opener: crate::workspace_ports::workspace_opener(),
        local_duckdb: crate::workspace_ports::local_duckdb(),
        feature_flags: crate::workspace_ports::feature_flags(),
        metric_usage: crate::workspace_ports::metric_usage(),
        tenancy: crate::workspace_ports::tenancy_membership(),
        platform_db: crate::workspace_ports::platform_db(),
    });
    let agentic = Arc::new(agentic_pipeline::state::new_agentic_state(
        CancellationToken::new(),
        db.clone(),
        Arc::new(OxyThreadOwnerLookup::new(db.clone())),
        agentic_runtime::state::RunObservers::none(),
    ));
    // The driver ports over this replica's own `AgenticState`, as `oxy-server`
    // builds them (`agentic_surface::drivers_for`): one database, runtime
    // state and task router for the start, its drive and its registration.
    let drivers = agentic_pipeline::drivers::PipelineDrivers::agentic_drivers(
        agentic_pipeline::drivers::PipelineDeps {
            db: agentic.db.clone(),
            runtime: agentic.runtime.clone(),
            router: agentic.router.clone(),
        },
    );
    state.agentic_state = Some(agentic);
    Router::new()
        .route(
            START_ROUTE,
            post(start_ask_with(
                drivers.analytics,
                oxy_api_custom_apps_functions::staging_held::held_log(),
            )),
        )
        .with_state(oxy_server::driver_seams::custom_apps_agent_state(&state))
}

/// The fixture's workspace, plus an agent a bundle can ask, compiled with it:
/// the start reads the promoted revision, and an agent written to disk after
/// the compile is one it does not hold (#4022).
pub(crate) async fn workspace_with_an_agent() -> Fixture {
    fixture_with(&[("ask.agentic.yml", "llm:\n  ref: none\n")]).await
}

/// `POST …/agents/ask/asks`, and the run row it inserted.
///
/// The fixture's workspace configures no database, so the pipeline refuses to
/// build and the start answers `500` after marking the run failed. The row is
/// inserted before that, by the same statement a `202` goes through, and it
/// is the workspace's only run.
pub(crate) async fn started_run(f: &Fixture) -> agentic_runtime::entity::run::Model {
    let (status, body) = send(
        &replica(&f.t.db),
        Request::post(format!("/projects/{}/agents/ask/asks", f.workspace_id))
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "v": 1, "question": "how many orders?" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert!(
        status == StatusCode::ACCEPTED || status == StatusCode::INTERNAL_SERVER_ERROR,
        "start: {status} {body}"
    );
    let rows =
        f.t.db
            .query_all_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "SELECT id FROM agentic_runs WHERE workspace_id = $1",
                [f.workspace_id.into()],
            ))
            .await
            .expect("runs of the workspace");
    assert_eq!(rows.len(), 1, "the start inserts exactly one run: {body}");
    let run_id: String = rows[0].try_get("", "id").expect("id");
    agentic_runtime::crud::get_run(&f.t.db, &run_id)
        .await
        .expect("run lookup")
        .expect("the start registers a run")
}

/// A root run of `workspace` carrying `metadata`, as recovery would read it.
pub(crate) async fn root_with(
    db: &DatabaseConnection,
    workspace: Uuid,
    metadata: Value,
) -> agentic_runtime::entity::run::Model {
    let id = Uuid::new_v4().to_string();
    agentic_runtime::crud::insert_run(db, &id, "q", None, "analytics", Some(metadata), workspace)
        .await
        .expect("insert_run");
    agentic_runtime::crud::get_run(db, &id)
        .await
        .expect("run lookup")
        .expect("the run")
}

pub(crate) async fn gate(workspace: Uuid) -> CustomAppContext {
    check_custom_app_gates(&HeaderMap::new(), workspace)
        .await
        .unwrap_or_else(|_| panic!("the guest passes the gate"))
}

/// The tick's platform, as recovery is handed it.
pub(crate) async fn tick_platform() -> (Arc<dyn PlatformContext>, tempfile::TempDir) {
    let (platform, dir) = driver_platform().await;
    assert_eq!(
        platform.subject(),
        None,
        "the control: a driver's own platform carries no caller"
    );
    let platform: Arc<dyn PlatformContext> = platform;
    (platform, dir)
}
