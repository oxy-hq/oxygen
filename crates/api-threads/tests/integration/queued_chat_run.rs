//! A queued chat run (`TaskSpec::Custom { kind: "analytics_chat_run" }`),
//! driven by production's `ChatRunExecutor`, and the requester record recovery
//! drives a chat run's root as.
//!
//! Most tests seed the run the way `create_run`'s `queue_chat` does
//! (`queued_run::seed_queued_analytics_run`, with the requester the request
//! resolved) and either hand the claim to the executor, as a worker that
//! claimed it would, or let a latency-worker pass find it; the last two call
//! the start's own `queueable_chat` and `queue_chat`.
//!
//! No LLM is reachable from a test and the workspace names no model, so no
//! chat here answers: its pipeline refuses to build. That is enough to see
//! what the executor decides — who the run is for, that its pipeline starts at
//! most once, and what a re-claim reports — which is the half that matters
//! when the pod driving a chat is killed mid-run.
//!
//! Since depth E6 (5/5) the cases that drive recovery through the caller
//! resolver are elsewhere, since that resolver is `oxy-api-custom-apps`' and a
//! surface may not depend on another, not even for tests: the two that also
//! drive the chat executor are `oxy-server`'s `queued_chat_recovery`, and the
//! two that drive only the resolver are `oxy-api-custom-apps`'
//! `recovery_requester_record`.
//!
//! Run with:
//! `cargo nextest run -p oxy-api-threads --test integration -E 'test(queued_chat_run)'`

use std::sync::Arc;

use agentic_core::delegation::TaskOutcome;
use agentic_pipeline::platform::{PlatformContext, Requester};
use agentic_pipeline::queued_run::INTERRUPTED_MESSAGE;
use agentic_pipeline::run_execution::begin_execution;
use agentic_runtime::crud;
use oxy_airconductor::crud as queue_crud;
use oxy_api_threads::chat_run::prepare;
use oxy_authz::WorkspaceRole;
use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
use serde_json::{Value, json};
use uuid::Uuid;

// The bare platform and thread lookup oxy-workspace-runtime's
// `run_routes_workspace_scope` defines, copied here with this file (depth E6
// 4/5): that group is not reachable from this one.
mod fakes;
// The fixture and the executor these tests build, shared with the groups that
// hold the cases needing another surface (depth E6, 5/5): see `fixture.rs`.
mod chat_fixture;
mod fixture;
use chat_fixture::claim;
use fixture::{AGENT, Fixture, GREET, HOST, began, fixture, queued_chat, report, requester};

/// The identity half: the context the executor builds is the requester's, at
/// the role the request resolved — where a driver tick's own has no subject
/// at all, which `airhouse_managed` mints a system Admin for.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_chat_is_prepared_as_its_requester_at_the_recorded_role() {
    let f = fixture().await;
    for (recorded, expected) in [
        (Some("member"), Some(WorkspaceRole::Member)),
        (Some("owner"), Some(WorkspaceRole::Owner)),
        (None, None),
    ] {
        let run_id = queued_chat(&f, Some(&requester(&f, recorded))).await;
        let run = crud::get_run(&f.db, &run_id).await.unwrap().unwrap();

        let built = Built::default();
        let prepared = prepare(&f.db, &run, &built)
            .await
            .expect("the requester's context");

        let (subject, role) = built.take().expect("prepare built the requester's context");
        assert_eq!(subject, Some(f.user_id), "{recorded:?}");
        assert_eq!(role, expected, "{recorded:?}");
        assert_eq!(prepared.chat.agent_id, AGENT);
        assert_eq!(prepared.chat.workspace_id, f.workspace_id);
    }
}

/// The requester-context port, over the workspace runtime's builder exactly
/// as `oxy-server`'s adapter is, remembering the subject and role of the
/// context it built: [`prepare`] hands its caller only the platform face, and
/// these are what the test above holds it to.
#[derive(Default)]
struct Built(std::sync::Mutex<Option<(Option<Uuid>, Option<WorkspaceRole>)>>);

impl Built {
    fn take(&self) -> Option<(Option<Uuid>, Option<WorkspaceRole>)> {
        self.0.lock().expect("not poisoned").take()
    }
}

#[async_trait::async_trait]
impl oxy_api_threads::ports::RequesterContexts for Built {
    async fn context(
        &self,
        db: &sea_orm::DatabaseConnection,
        workspace_id: Uuid,
        requester: &Requester,
    ) -> Result<Arc<dyn PlatformContext>, oxy_api_threads::ports::RequesterContextError> {
        let ctx = oxy_workspace_runtime::queued_analytics::requester::requester_context(
            db,
            workspace_id,
            requester,
            &HOST,
        )
        .await
        .map_err(|e| oxy_api_threads::ports::RequesterContextError::Unreadable(e.to_string()))?;
        *self.0.lock().expect("not poisoned") = Some((ctx.subject(), ctx.role()));
        Ok(Arc::new(ctx))
    }

    async fn platform(
        &self,
        _db: &sea_orm::DatabaseConnection,
        _root: &agentic_runtime::entity::run::Model,
    ) -> Result<Option<Arc<dyn PlatformContext>>, oxy_api_threads::ports::RequesterContextError>
    {
        unreachable!("prepare builds the context from the recorded requester")
    }
}

/// No record, no drive: failed on its own log, nothing begun.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_with_no_requester_is_failed_not_driven_as_the_driver() {
    let f = fixture().await;
    let run_id = queued_chat(&f, None).await;

    let (events, outcome) = report(claim(&f.db, &run_id).await).await;

    assert!(
        matches!(&outcome, TaskOutcome::Failed(m) if m.contains("no requester")),
        "{outcome:?}"
    );
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].0, "error");
    assert!(!began(&f.db, &run_id).await);
}

/// A recorded role that is not a workspace role is refused rather than read as
/// "no role" — a typo must not become a different credential.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_whose_role_does_not_read_back_is_failed() {
    let f = fixture().await;
    let run_id = queued_chat(&f, Some(&requester(&f, Some("root")))).await;

    let (_, outcome) = report(claim(&f.db, &run_id).await).await;

    assert!(
        matches!(&outcome, TaskOutcome::Failed(m) if m.contains("not a workspace role")),
        "{outcome:?}"
    );
    assert!(!began(&f.db, &run_id).await);
}

/// The re-claim, with the first attempt alive: a claim handed on under a
/// driver still executing writes nothing and comes back later.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_claim_steps_aside_while_the_first_attempt_is_beating() {
    let f = fixture().await;
    let run_id = queued_chat(&f, Some(&requester(&f, Some("member")))).await;
    assert!(begin_execution(&f.db, &run_id).await.unwrap());

    let (events, outcome) = report(claim(&f.db, &run_id).await).await;

    assert!(
        matches!(outcome, TaskOutcome::Deferred { .. }),
        "{outcome:?}"
    );
    assert!(events.is_empty(), "{events:?}");
    let run = crud::get_run(&f.db, &run_id).await.unwrap().unwrap();
    assert_eq!(run.task_status.as_deref(), Some("running"));
}

/// The re-claim after the driving pod died: the first attempt began the chat
/// and went quiet, there is no checkpoint. The chat is closed with a sentence
/// its user can act on, on the log its stream reads, and not started again.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_claim_closes_a_chat_whose_attempt_went_quiet() {
    let f = fixture().await;
    let run_id = queued_chat(&f, Some(&requester(&f, Some("member")))).await;
    assert!(begin_execution(&f.db, &run_id).await.unwrap());
    f.db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE analytics_run_extensions \
         SET execution_heartbeat_at = now() - interval '5 minutes' WHERE run_id = $1",
        [run_id.clone().into()],
    ))
    .await
    .expect("age the heartbeat");

    let (events, outcome) = report(claim(&f.db, &run_id).await).await;

    assert!(
        matches!(&outcome, TaskOutcome::Failed(m) if m == INTERRUPTED_MESSAGE),
        "{outcome:?}"
    );
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].0, "error");
    assert_eq!(events[0].1["message"], json!(INTERRUPTED_MESSAGE));
}

/// A start that fails through the analytics driver port (depth agentic-4 B3)
/// still ends the chat: the attempt took the run, so the failure is reported
/// on the channels a running pipeline uses, with the start's own error text,
/// unchanged; a re-claim does not start it again; and a latency pass closes
/// the run's row `failed` with that text and a terminal `error` on its log.
///
/// The fixture's agent names no usable model, so every start here fails after
/// the stamp: the failure is the pipeline's, reached through the port.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_chat_whose_start_fails_through_the_port_closes_with_a_terminal_error() {
    let f = fixture().await;
    let db = &f.db;

    // The attempt, as a worker that claimed it would hand it over.
    let run_id = queued_chat(&f, Some(&requester(&f, Some("member")))).await;
    let (events, outcome) = report(claim(db, &run_id).await).await;
    let TaskOutcome::Failed(message) = &outcome else {
        panic!("the start fails through the port: {outcome:?}");
    };
    assert_ne!(message, INTERRUPTED_MESSAGE, "the start's own error");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].0, "error", "a terminal event");
    assert_eq!(
        events[0].1["message"],
        json!(message),
        "the text, unchanged"
    );
    assert!(began(db, &run_id).await, "the attempt took the run first");

    // A re-claim finds the run begun: it never starts the pipeline again.
    let (_, again) = report(claim(db, &run_id).await).await;
    assert!(
        !matches!(&again, TaskOutcome::Failed(m) if m == message),
        "a second claim started the chat again: {again:?}"
    );

    // Through the queue, on a chat of its own: the row closes.
    let queued = queued_chat(&f, Some(&requester(&f, Some("member")))).await;
    let run = drive_by_latency_passes(&f, &queued).await;
    assert_eq!(run.task_status.as_deref(), Some("failed"));
    assert!(
        run.error_message
            .as_deref()
            .is_some_and(|m| m.contains(message.as_str())),
        "the row carries the start's error: {:?}",
        run.error_message
    );
    assert!(began(db, &queued).await);
    let log = crud::get_all_events(db, &queued).await.unwrap();
    assert!(
        log.iter().any(|e| e.event_type == "error"),
        "no terminal event on the log: {:?}",
        log.iter().map(|e| &e.event_type).collect::<Vec<_>>()
    );
}

/// Latency-worker passes over `f`'s workspace, with production's chat
/// executor over the port, until `run_id` is no longer `running`; its row.
async fn drive_by_latency_passes(f: &Fixture, run_id: &str) -> agentic_runtime::entity::run::Model {
    use agentic_core::task_executor::CustomTaskRegistry;
    use agentic_pipeline::platform::IdentityResolver;
    use agentic_runtime::queued_run::CHAT_RUN_KIND;
    use agentic_runtime::state::RuntimeState;

    let db = &f.db;
    let mut registry = CustomTaskRegistry::new();
    registry.register(CHAT_RUN_KIND, Arc::new(chat_fixture::executor(db)));
    let registry = Arc::new(registry);
    let state = Arc::new(RuntimeState::telling_nobody());
    let base: Arc<dyn PlatformContext> = Arc::new(
        oxy_workspace_runtime::queued_analytics::requester::requester_context(
            db,
            f.workspace_id,
            &requester(f, Some("member")),
            &HOST,
        )
        .await
        .expect("the member's context"),
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        agentic_pipeline::recovery::recover_pending_global_runs(
            db.clone(),
            state.clone(),
            base.clone(),
            Arc::new(IdentityResolver),
            agentic_core::task_router::noop_router(),
            Some(f.workspace_id),
            registry.clone(),
            agentic_pipeline::recovery::DrivePolicy::ALL,
        )
        .await;
        let run = crud::get_run(db, run_id).await.unwrap().unwrap();
        if run.task_status.as_deref() != Some("running") {
            return run;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the queued chat was never driven"
        );
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

/// [`chat_start`] is the builder a claimed chat was driven with before the
/// port (`agentic_pipeline::queued_run::chat_builder` plus `existing_run`),
/// field for field: the thread, the thinking mode and the recorded runtime
/// travel, the run is the existing one, and nothing is installed over the
/// default human-input provider.
#[tokio::test(flavor = "multi_thread")]
async fn a_claimed_chat_starts_with_what_the_handler_started_it_with() {
    use agentic_runtime::drivers::RecordedRuntime;
    use agentic_runtime::queued_run::ChatStart;
    use agentic_runtime::thinking_mode::ThinkingMode;
    use oxy_api_threads::chat_run::chat_start;

    let workspace_id = Uuid::new_v4();
    let thread_id = Uuid::new_v4();
    for (mode, runtime) in [
        (ThinkingMode::Auto, None),
        (ThinkingMode::ExtendedThinking, Some("react".to_string())),
    ] {
        let chat = ChatStart {
            workspace_id,
            agent_id: AGENT.into(),
            question: "how did the stores do?".into(),
            thread_id: Some(thread_id),
            thinking_mode: mode,
            recorded_runtime: runtime.clone(),
        };
        let start = chat_start(
            &chat,
            Arc::new(fakes::Platform { workspace_id }),
            "run-1".into(),
        );
        assert_eq!(start.agent_id, AGENT);
        assert_eq!(start.question, chat.question);
        assert_eq!(start.workspace_id, workspace_id);
        assert_eq!(start.thread_id, Some(thread_id));
        assert_eq!(start.thinking_mode, mode);
        assert_eq!(start.recorded_runtime, RecordedRuntime::Read(runtime));
        assert_eq!(start.existing_run.as_deref(), Some("run-1"));
        assert!(start.human_input.is_none());
        assert!(start.run_metadata.is_empty());
        assert!(!start.analytics_sql_mode);
    }
}

/// A member's context, wrapped to answer as a workspace preview's does.
struct PreviewOf(oxy_workspace_runtime::project_ctx::OxyProjectContext);

#[async_trait::async_trait]
impl agentic_pipeline::platform::ProjectContext for PreviewOf {
    async fn resolve_connector(&self, db: &str) -> Option<agentic_connector::ConnectorConfig> {
        self.0.resolve_connector(db).await
    }
    async fn resolve_model(
        &self,
        model_ref: Option<&str>,
        explicit: bool,
    ) -> Option<agentic_core::llm::ResolvedModelInfo> {
        self.0.resolve_model(model_ref, explicit).await
    }
    async fn resolve_secret(&self, var: &str) -> Option<String> {
        self.0.resolve_secret(var).await
    }
    fn workspace_id(&self) -> Uuid {
        agentic_pipeline::platform::ProjectContext::workspace_id(&self.0)
    }
    fn requester(&self) -> Option<Requester> {
        self.0.requester()
    }
    fn is_workspace_preview(&self) -> bool {
        true
    }
}

#[async_trait::async_trait]
impl agentic_pipeline::platform::ConnectorProvider for PreviewOf {
    async fn get_connector(
        &self,
        name: &str,
    ) -> Result<Arc<dyn agentic_connector::DatabaseConnector>, String> {
        Err(format!("no connector {name}"))
    }
}

impl agentic_pipeline::platform::SemanticWorkspace for PreviewOf {
    /// No rollup tier: a test host runs no rebuild worker.
    fn rollup_manifests(&self) -> Option<std::sync::Arc<dyn agentic_automation::RollupManifests>> {
        None
    }

    fn database_configs(&self) -> Vec<oxy_airlayer_compat::DatabaseConfig> {
        vec![]
    }
}

#[async_trait::async_trait]
impl agentic_pipeline::platform::WorkspaceHost for PreviewOf {
    fn workspace_path(&self) -> Option<&std::path::Path> {
        None
    }
    async fn get_integration(
        &self,
        name: &str,
    ) -> Result<agentic_core::workspace_host::IntegrationConfig, String> {
        Err(format!("no integration {name}"))
    }
    async fn list_automation_files(&self) -> Result<Vec<std::path::PathBuf>, String> {
        Ok(vec![])
    }
    async fn resolve_automation_yaml(
        &self,
        _r: &str,
    ) -> Result<String, agentic_pipeline::WorkspaceReadError> {
        Err("unused".into())
    }
}

/// Which starts go on the queue: a plain chat from a request that resolved who
/// asked. The Builder domain, onboarding and auto-accept edit the working copy;
/// a preview's platform holds its writes in its own process; a start on a
/// branch is built on that branch, which a driver would not rebuild; and a
/// context with no requester could only be driven as the driver. Those stay in
/// the request's process.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_plain_chat_with_a_requester_is_started_on_the_queue() {
    use agentic_pipeline::queued_run::ChatAdmission;

    let f = fixture().await;
    let member = || async {
        oxy_workspace_runtime::queued_analytics::requester::requester_context(
            &f.db,
            f.workspace_id,
            &requester(&f, Some("member")),
            &HOST,
        )
        .await
        .expect("a member's context")
    };
    let plain = ChatAdmission::default();

    assert_eq!(
        plain.queueable(&member().await),
        Some(requester(&f, Some("member")))
    );

    for stays in [
        ChatAdmission {
            auto_accept: true,
            ..Default::default()
        },
        ChatAdmission {
            working_copy_branch: Some("feat-x".into()),
            ..Default::default()
        },
    ] {
        assert_eq!(stays.queueable(&member().await), None, "{stays:?}");
    }
    assert_eq!(
        plain.queueable(&PreviewOf(member().await)),
        None,
        "a preview's platform"
    );
    let nobody = fakes::Platform {
        workspace_id: f.workspace_id,
    };
    assert_eq!(plain.queueable(&nobody), None, "no requester, no queue");
}

/// The `/agentic-workflows` router as a member of the fixture's workspace
/// reaches it, with the workflow `GREET` on disk, and queued starts switched on
/// or off as the host's flag would.
async fn workflow_app(
    f: &Fixture,
    queued_starts: bool,
) -> (axum::Router, Arc<agentic_http::AgenticState>) {
    std::fs::create_dir_all(f._dir.path().join("automations")).unwrap();
    std::fs::write(
        f._dir.path().join("automations/greet.automation.yml"),
        GREET,
    )
    .unwrap();
    let context = Arc::new(
        oxy_workspace_runtime::queued_analytics::requester::requester_context(
            &f.db,
            f.workspace_id,
            &requester(f, Some("member")),
            &HOST,
        )
        .await
        .expect("a member's context"),
    );
    let platform: Arc<dyn PlatformContext> = context;
    let state = Arc::new(
        agentic_pipeline::state::new_agentic_state(
            tokio_util::sync::CancellationToken::new(),
            f.db.clone(),
            Arc::new(fakes::NoThreads),
            agentic_runtime::state::RunObservers::none(),
        )
        .with_queued_starts(queued_starts),
    );
    let user = oxy_authz::AuthenticatedUser {
        id: f.user_id,
        email: Some("member@acme.test".into()),
        name: "Member".into(),
        picture: None,
        status: oxy_authz::UserStatus::Active,
        credential: None,
    };
    let app = axum::Router::new()
        .nest(
            "/agentic-workflows",
            agentic_http::automation_router(
                state.clone(),
                agentic_pipeline::drivers::PipelineDrivers::over(&state),
            ),
        )
        .layer(axum::Extension(platform))
        .layer(axum::Extension(oxy_authn::request_principal(&user, None)))
        .layer(axum::Extension(user));
    (app, state)
}

async fn post(app: &axum::Router, uri: &str, body: Value) -> (axum::http::StatusCode, Value) {
    use tower::ServiceExt;
    let response = app
        .clone()
        .oneshot(
            axum::http::Request::post(uri)
                .header("content-type", "application/json")
                .body(axum::body::Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// A workflow started on a `?branch=` keeps its co-located coordinator: its
/// context is that branch's, and a driver would rebuild the promoted one. So
/// does a preview's, and one with no requester.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_workflow_started_for_a_requester_off_any_branch_is_queued() {
    use agentic_pipeline::queued_run::AutomationAdmission;

    let f = fixture().await;
    let member = oxy_workspace_runtime::queued_analytics::requester::requester_context(
        &f.db,
        f.workspace_id,
        &requester(&f, Some("member")),
        &HOST,
    )
    .await
    .expect("a member's context");
    assert_eq!(
        AutomationAdmission::default().queueable(&member),
        Some(requester(&f, Some("member")))
    );
    let on_a_branch = AutomationAdmission {
        working_copy_branch: Some("feat-x".into()),
    };
    assert_eq!(on_a_branch.queueable(&member), None);
    assert_eq!(
        AutomationAdmission::default().queueable(&PreviewOf(member)),
        None
    );
    let nobody = fakes::Platform {
        workspace_id: f.workspace_id,
    };
    assert_eq!(AutomationAdmission::default().queueable(&nobody), None);

    // Through the route: the same start on a branch is not queued `Global`.
    let (app, _) = workflow_app(&f, true).await;
    let (status, body) = post(
        &app,
        "/agentic-workflows/runs?branch=feat-x",
        json!({ "workflow_ref": "automations/greet.automation.yml" }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let run_id = body["run_id"].as_str().expect("run_id");
    let run = crud::get_run(&f.db, run_id).await.unwrap().unwrap();
    assert_eq!(Requester::recorded(run.metadata.as_ref()).unwrap(), None);
    let entry = queue_crud::get_queue_entry(&f.db, run_id)
        .await
        .unwrap()
        .unwrap();
    assert!(entry.scope_owned, "driven by the request's own coordinator");
}

/// With queued starts switched off (the host's flag, off by default), a member's
/// workflow start keeps its co-located coordinator and records no requester, as
/// it did before the queue: a driver from an older build would run a queued one
/// on its own subject-less context.
#[tokio::test(flavor = "multi_thread")]
async fn with_queued_starts_off_a_members_workflow_keeps_its_own_coordinator() {
    let f = fixture().await;
    let (app, state) = workflow_app(&f, false).await;
    let (status, body) = post(
        &app,
        "/agentic-workflows/runs",
        json!({ "workflow_ref": "automations/greet.automation.yml" }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let run_id = body["run_id"].as_str().expect("run_id");
    let run = crud::get_run(&f.db, run_id).await.unwrap().unwrap();
    assert_eq!(Requester::recorded(run.metadata.as_ref()).unwrap(), None);
    let entry = queue_crud::get_queue_entry(&f.db, run_id)
        .await
        .unwrap()
        .unwrap();
    assert!(entry.scope_owned, "driven by the request's own coordinator");
    assert!(
        state.cancel_txs.contains_key(run_id),
        "registered here, as a co-located run is"
    );
}

/// A Stop on a queued workflow nothing ever claimed closes it on the spot: no
/// driver holds it, and on a deployment with no node to drive it none ever
/// would, so the flag alone left it `running` forever. A run a driver holds (a
/// `claimed` entry) is still its driver's to close: the cancel writes the
/// durable flag and leaves the row. A scoped run with nothing driving it in
/// this process is closed on the spot too, as `failed`.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_closes_a_never_claimed_workflow_and_leaves_a_claimed_one_to_its_driver() {
    let f = fixture().await;
    let db = &f.db;
    let (app, _) = workflow_app(&f, true).await;
    let start = || async {
        let (status, body) = post(
            &app,
            "/agentic-workflows/runs",
            json!({ "workflow_ref": "automations/greet.automation.yml" }),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::OK, "{body}");
        body["run_id"].as_str().expect("run_id").to_string()
    };

    // Never claimed: closed by the cancel, run and queue row both.
    let run_id = start().await;
    let (status, _) = post(
        &app,
        &format!("/agentic-workflows/runs/{run_id}/cancel"),
        json!({}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::NO_CONTENT);
    let run = crud::get_run(db, &run_id).await.unwrap().unwrap();
    assert_eq!(run.task_status.as_deref(), Some("cancelled"));
    assert!(run.cancel_requested_at.is_some());
    let entry = queue_crud::get_queue_entry(db, &run_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "cancelled");
    assert!(
        !agentic_pipeline::queued_run::held_by_the_queue(
            db,
            &oxy_airconductor::task_queue::DurableTaskQueue,
            &run_id
        )
        .await
        .unwrap()
    );

    // Claimed by a driver: left to it.
    let claimed = start().await;
    queue_crud::claim_task_under_root(db, "some-driver", &claimed)
        .await
        .unwrap()
        .expect("claimed");
    let (status, _) = post(
        &app,
        &format!("/agentic-workflows/runs/{claimed}/cancel"),
        json!({}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::NO_CONTENT);
    let run = crud::get_run(db, &claimed).await.unwrap().unwrap();
    assert_eq!(
        run.task_status.as_deref(),
        Some("running"),
        "left to the driver"
    );
    assert!(
        run.cancel_requested_at.is_some(),
        "the flag the driver polls"
    );
    assert!(
        agentic_pipeline::queued_run::held_by_the_queue(
            db,
            &oxy_airconductor::task_queue::DurableTaskQueue,
            &claimed
        )
        .await
        .unwrap()
    );

    // A scoped run whose coordinator is gone: closed here.
    let scoped = Uuid::new_v4().to_string();
    crud::insert_run(
        db,
        &scoped,
        "workflow: x",
        None,
        "workflow",
        None,
        f.workspace_id,
    )
    .await
    .unwrap();
    queue_crud::enqueue_task(
        db,
        &scoped,
        &scoped,
        None,
        &agentic_core::delegation::TaskSpec::Automation {
            workflow_ref: "automations/greet.automation.yml".into(),
            variables: None,
            retry_from_run_id: None,
            cache_enabled: false,
            body: None,
            initial_render_context: None,
        },
        None,
        agentic_core::airconductor::TaskScope::Scoped,
    )
    .await
    .unwrap();
    let (status, _) = post(
        &app,
        &format!("/agentic-workflows/runs/{scoped}/cancel"),
        json!({}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::NO_CONTENT);
    let run = crud::get_run(db, &scoped).await.unwrap().unwrap();
    assert_eq!(run.task_status.as_deref(), Some("failed"));
    assert_eq!(run.error_message.as_deref(), Some("cancelled by user"));
}
