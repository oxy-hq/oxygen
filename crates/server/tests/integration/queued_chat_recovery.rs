//! A queued chat run, claimed by production's `ChatRunExecutor`
//! (`oxy-api-threads`) and driven by recovery through the custom-app ask's
//! `CallerRunResolver` (`oxy-api-custom-apps`), which drives a run that
//! records its requester as them: a latency pass drives a seeded chat to a
//! terminal event, and a chat the start queued is driven by whichever driver
//! claims it.
//!
//! From `oxy-api-threads`' `queued_chat_run` (depth E6, 5/5): these two cases
//! need both surfaces, and a surface may not depend on another, not even for
//! tests (`internal-docs/domain-boundaries.md` S3). They build on that group's
//! fixture and executor, `#[path]`-included below.

use std::sync::Arc;
use std::time::{Duration, Instant};

use agentic_core::task_executor::CustomTaskRegistry;
use agentic_pipeline::platform::{IdentityResolver, PlatformContext};
use agentic_pipeline::queued_run::{CHAT_RUN_KIND, INTERRUPTED_MESSAGE};
use agentic_runtime::crud;
use agentic_runtime::requester::Requester;
use agentic_runtime::state::RuntimeState;
use oxy_airconductor::crud as queue_crud;
use oxy_api_custom_apps_agent::agent_ask::caller::CallerRunResolver;
use serde_json::json;

#[path = "../../../threads/api/tests/integration/queued_chat_run/chat_fixture.rs"]
#[allow(dead_code)]
mod chat_fixture;
#[path = "../../../threads/api/tests/integration/queued_chat_run/fixture.rs"]
#[allow(dead_code)]
pub(crate) mod fixture;
use chat_fixture::executor;
use fixture::{AGENT, HOST, began, fixture, queued_chat, requester};

/// The caller resolver recovery is handed, over the identity resolver and the
/// fixture's host, through the agent surface's port.
fn caller_resolver(db: &sea_orm::DatabaseConnection) -> Arc<CallerRunResolver> {
    Arc::new(CallerRunResolver::new(
        db.clone(),
        Arc::new(IdentityResolver),
        oxy_server::surface_contexts::custom_apps_agent::AgentWorkspacesAdapter::port(HOST.clone()),
    ))
}

/// Through the queue: a latency-worker pass finds the chat, the executor takes
/// the stamp and starts its pipeline once, and the pipeline's failure reaches
/// the run's row and, as a terminal `error`, its log.
#[tokio::test(flavor = "multi_thread")]
async fn a_latency_pass_drives_a_queued_chat_to_a_terminal_event() {
    let f = fixture().await;
    let db = &f.db;
    let run_id = queued_chat(&f, Some(&requester(&f, Some("member")))).await;
    let mut registry = CustomTaskRegistry::new();
    registry.register(CHAT_RUN_KIND, Arc::new(executor(db)));
    let registry = Arc::new(registry);
    let state = Arc::new(RuntimeState::telling_nobody());
    // Stands in for the tick's platform; what matters is that the resolver
    // replaces it with the requester's.
    let base: Arc<dyn PlatformContext> = Arc::new(
        oxy_workspace_runtime::queued_analytics::requester::requester_context(
            db,
            f.workspace_id,
            &requester(&f, None),
            &HOST,
        )
        .await
        .expect("a workspace context"),
    );

    let deadline = Instant::now() + Duration::from_secs(60);
    let run = loop {
        agentic_pipeline::recovery::recover_pending_global_runs(
            db.clone(),
            state.clone(),
            base.clone(),
            caller_resolver(db),
            agentic_core::task_router::noop_router(),
            Some(f.workspace_id),
            registry.clone(),
            agentic_pipeline::recovery::DrivePolicy::ALL,
        )
        .await;
        let run = crud::get_run(db, &run_id).await.unwrap().unwrap();
        if run.task_status.as_deref() != Some("running") {
            break run;
        }
        assert!(
            Instant::now() < deadline,
            "the queued chat was never driven"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    };

    assert_eq!(run.task_status.as_deref(), Some("failed"));
    assert_ne!(run.error_message.as_deref(), Some(INTERRUPTED_MESSAGE));
    assert!(began(db, &run_id).await, "the attempt took the run first");
    let events = crud::get_all_events(db, &run_id).await.unwrap();
    assert!(
        events.iter().any(|e| e.event_type == "error"),
        "no terminal event on the log: {:?}",
        events.iter().map(|e| &e.event_type).collect::<Vec<_>>()
    );
}

/// The start itself, end to end: `queue_chat` seeds the run as the request's
/// member, a latency pass drives it on the queue, and the pipeline's own
/// failure reaches the run's log. An agent that does not exist is refused on
/// the start, before any run exists.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_chat_start_is_driven_by_whichever_driver_claims_it() {
    let f = fixture().await;
    let db = &f.db;
    let who = requester(&f, Some("member"));
    let platform: Arc<dyn PlatformContext> = Arc::new(
        oxy_workspace_runtime::queued_analytics::requester::requester_context(
            db,
            f.workspace_id,
            &who,
            &HOST,
        )
        .await
        .expect("a member's context"),
    );
    let chat = |agent: &str| agentic_pipeline::queued_run::ChatStart {
        workspace_id: f.workspace_id,
        agent_id: agent.into(),
        question: "how did the stores do?".into(),
        thread_id: None,
        thinking_mode: Default::default(),
        recorded_runtime: None,
    };

    let refused =
        agentic_pipeline::queued_run::queue_chat(db, &platform, chat("no_such_agent"), who.clone())
            .await
            .expect_err("an agent that does not exist");
    assert!(
        matches!(
            &refused,
            agentic_pipeline::queued_run::QueueChatError::Agent(e) if !e.is_retryable()
        ),
        "{refused:?}"
    );

    let run_id = agentic_pipeline::queued_run::queue_chat(db, &platform, chat(AGENT), who.clone())
        .await
        .expect("queued");
    let run = crud::get_run(db, &run_id).await.unwrap().unwrap();
    assert_eq!(
        Requester::recorded(run.metadata.as_ref()).unwrap(),
        Some(who)
    );
    let entry = queue_crud::get_queue_entry(db, &run_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "queued");
    assert_eq!(entry.spec["kind"], json!(CHAT_RUN_KIND));

    let mut registry = CustomTaskRegistry::new();
    registry.register(CHAT_RUN_KIND, Arc::new(executor(db)));
    let registry = Arc::new(registry);
    let deadline = Instant::now() + Duration::from_secs(60);
    let run = loop {
        agentic_pipeline::recovery::recover_pending_global_runs(
            db.clone(),
            Arc::new(RuntimeState::telling_nobody()),
            platform.clone(),
            caller_resolver(db),
            agentic_core::task_router::noop_router(),
            Some(f.workspace_id),
            registry.clone(),
            agentic_pipeline::recovery::DrivePolicy::ALL,
        )
        .await;
        let run = crud::get_run(db, &run_id).await.unwrap().unwrap();
        if run.task_status.as_deref() != Some("running") {
            break run;
        }
        assert!(
            Instant::now() < deadline,
            "the queued chat was never driven"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert_eq!(run.task_status.as_deref(), Some("failed"));
    assert!(began(db, &run_id).await);
}
