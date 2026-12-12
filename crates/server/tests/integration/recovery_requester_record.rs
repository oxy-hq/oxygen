//! The custom-app ask's recovery resolver (`agent_ask::caller::CallerRunResolver`)
//! drives a run that records its requester as them, a chat's and a
//! workflow's alike, and leaves a run that records none on the tick's
//! platform.
//!
//! From `oxy-api-threads`' `queued_chat_run` (depth E6, 5/5), then
//! `oxy-api-custom-apps`' group. The resolver is `oxy-api-custom-apps-agent`'s
//! since domain CA3, and these cases sit in `oxy-server`'s group because a
//! surface's tests may not depend on a sibling surface
//! (`internal-docs/domain-boundaries.md` S3). They build on the queued chat
//! fixture `queued_chat_recovery` includes and the fakes `#[path]`-included
//! below; the cases that drive the chat executor and the resolver together
//! are `queued_chat_recovery`.
//!
//! Run with:
//! `cargo nextest run -p oxy-server --test integration -E 'test(recovery_requester_record)'`

use std::sync::Arc;
use std::time::{Duration, Instant};

use agentic_pipeline::platform::{IdentityResolver, PlatformContext, RunPlatformResolver};
use agentic_runtime::crud;
use agentic_runtime::requester::Requester;
use agentic_runtime::state::RuntimeState;
use oxy_airconductor::crud as queue_crud;
use oxy_api_custom_apps_agent::agent_ask::caller::CallerRunResolver;
use serde_json::{Value, json};

#[path = "../../../threads/api/tests/integration/queued_chat_run/fakes.rs"]
#[allow(dead_code)]
mod fakes;
// The queued chat fixture, as `queued_chat_recovery` includes it: a file may be
// loaded as a module only once per crate (`clippy::duplicate_mod`).
use crate::queued_chat_recovery::fixture::{GREET, HOST, fixture, queued_chat, requester};

/// Recovery's resolver drives a run that records its requester as them — a
/// chat its driver died in is resumed as the member who asked, not on the
/// tick's subject-less platform — and leaves every other run on the tick's.
#[tokio::test(flavor = "multi_thread")]
async fn recovery_drives_a_run_that_records_its_requester_as_them() {
    let f = fixture().await;
    let resolver = CallerRunResolver::new(
        f.db.clone(),
        Arc::new(IdentityResolver),
        oxy_server::surface_contexts::custom_apps_agent::AgentWorkspacesAdapter::port(HOST.clone()),
    );
    let base: Arc<dyn PlatformContext> = Arc::new(
        oxy_workspace_runtime::queued_analytics::requester::requester_context(
            &f.db,
            f.workspace_id,
            &requester(&f, None),
            &HOST,
        )
        .await
        .expect("a workspace context"),
    );

    let recorded = requester(&f, Some("member"));
    let run_id = queued_chat(&f, Some(&recorded)).await;
    let root = crud::get_run(&f.db, &run_id).await.unwrap().unwrap();
    let platform = resolver
        .platform_for(&root, base.clone())
        .await
        .expect("a platform");
    assert!(!Arc::ptr_eq(&platform, &base));
    assert_eq!(platform.requester(), Some(recorded));

    let unrecorded = queued_chat(&f, None).await;
    let root = crud::get_run(&f.db, &unrecorded).await.unwrap().unwrap();
    let platform = resolver.platform_for(&root, base.clone()).await.unwrap();
    assert!(
        Arc::ptr_eq(&platform, &base),
        "no record: the tick's platform"
    );
}

/// The `/agentic-workflows` router as `user` reaches it in `platform`, over
/// the drivers built for `state`.
fn workflows_app(
    state: &Arc<agentic_http::AgenticState>,
    platform: Arc<dyn PlatformContext>,
    user: oxy_authz::AuthenticatedUser,
) -> axum::Router {
    axum::Router::new()
        .nest(
            "/agentic-workflows",
            agentic_http::automation_router(
                state.clone(),
                agentic_pipeline::drivers::PipelineDrivers::over(state),
            ),
        )
        .layer(axum::Extension(platform))
        .layer(axum::Extension(oxy_authn::request_principal(&user, None)))
        .layer(axum::Extension(user))
}

/// `/agentic-workflows` runs, the same way: a run started for a requester is
/// seeded `Global` with who asked on its insert, nothing is registered in the
/// process that took the request, and a latency pass on any driver runs it to
/// the end — as that requester.
#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_started_for_a_requester_is_driven_from_the_queue() {
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    let f = fixture().await;
    let db = &f.db;
    std::fs::create_dir_all(f._dir.path().join("automations")).unwrap();
    std::fs::write(
        f._dir.path().join("automations/greet.automation.yml"),
        GREET,
    )
    .unwrap();
    let who = requester(&f, Some("member"));
    let context = Arc::new(
        oxy_workspace_runtime::queued_analytics::requester::requester_context(
            db,
            f.workspace_id,
            &who,
            &HOST,
        )
        .await
        .expect("a member's context"),
    );
    let platform: Arc<dyn PlatformContext> = context;
    let state = Arc::new(
        agentic_pipeline::state::new_agentic_state(
            tokio_util::sync::CancellationToken::new(),
            db.clone(),
            Arc::new(fakes::NoThreads),
            agentic_runtime::state::RunObservers::none(),
        )
        .with_queued_starts(true),
    );
    let user = oxy_authz::AuthenticatedUser {
        id: f.user_id,
        email: Some("member@acme.test".into()),
        name: "Member".into(),
        picture: None,
        status: oxy_authz::UserStatus::Active,
        credential: None,
    };
    let app = workflows_app(&state, platform.clone(), user);

    let response = app
        .oneshot(
            Request::post("/agentic-workflows/runs")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "workflow_ref": "automations/greet.automation.yml" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let body: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap(),
    )
    .unwrap();
    let run_id = body["run_id"].as_str().expect("run_id").to_string();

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
    assert!(!entry.scope_owned, "Global: any driver may take it");
    assert!(!state.notifiers.contains_key(&run_id));
    assert!(!state.cancel_txs.contains_key(&run_id));

    let deadline = Instant::now() + Duration::from_secs(60);
    let run = loop {
        agentic_pipeline::recovery::recover_pending_global_runs(
            db.clone(),
            Arc::new(RuntimeState::telling_nobody()),
            platform.clone(),
            Arc::new(CallerRunResolver::new(
                db.clone(),
                Arc::new(IdentityResolver),
                oxy_server::surface_contexts::custom_apps_agent::AgentWorkspacesAdapter::port(
                    HOST.clone(),
                ),
            )),
            agentic_core::task_router::noop_router(),
            Some(f.workspace_id),
            agentic_core::task_executor::CustomTaskRegistry::without_host_kinds(),
            agentic_pipeline::recovery::DrivePolicy::ALL,
        )
        .await;
        let run = crud::get_run(db, &run_id).await.unwrap().unwrap();
        if !matches!(
            run.task_status.as_deref(),
            Some("running" | "delegating" | "waiting_on_child" | "waiting_on_children")
        ) {
            break run;
        }
        assert!(
            Instant::now() < deadline,
            "the queued workflow was never finished"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert_eq!(
        run.task_status.as_deref(),
        Some("done"),
        "{:?}",
        run.error_message
    );
}
