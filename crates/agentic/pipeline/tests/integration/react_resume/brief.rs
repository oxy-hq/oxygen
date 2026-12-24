//! A brief agent (`instructions:` only) as an automation step: one model call,
//! no runtime pick, and a row that says so.

use agentic_core::delegation::TaskOutcome;

use super::no_person::{child_row, execute_child, finish};
use super::*;

/// An OpenAI-compatible model that answers `one sentence`, and the brief
/// agent that calls it.
async fn brief_host() -> (wiremock::MockServer, Arc<Host>) {
    let body = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"one sentence\"},",
        "\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::any())
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_raw(body, "text/event-stream"))
        .mount(&server)
        .await;
    let agent = format!(
        "llm:\n  vendor: openai_compat\n  model: m\n  api_key: k\n  base_url: {}\n\
         instructions: Write one sentence.\n",
        server.uri()
    );
    let host = Host {
        agent: Box::leak(agent.into_boxed_str()),
        ..Host::build(true, vec![])
    };
    (server, Arc::new(host))
}

/// The step answers with its one call and its row is stamped `brief`. Claimed
/// again after a crash, it holds no log to continue, so it calls once more.
#[tokio::test(flavor = "multi_thread")]
async fn a_brief_step_is_stamped_and_starts_over_when_reclaimed() {
    let db = db().await;
    let (server, host) = brief_host().await;
    let run_id = child_row(&db, Uuid::new_v4(), None).await;
    for attempt in 1..=2 {
        let task = execute_child(&db, &host, &run_id, None).await;
        let (outcome, _) = finish(task).await;
        assert!(
            matches!(outcome, TaskOutcome::Done { ref answer, .. } if answer == "one sentence"),
            "attempt {attempt}: {outcome:?}"
        );
        let calls = server.received_requests().await.unwrap().len();
        assert_eq!(calls, attempt, "one call per attempt");
        let row = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(row.metadata.unwrap()["runtime"], "brief");
    }
    assert_eq!(host.engines_built.load(Ordering::SeqCst), 0, "no react");
    assert_eq!(host.fsm_params.load(Ordering::SeqCst), 0, "no fsm");
}
