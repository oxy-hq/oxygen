use super::*;
use proptest::prelude::*;
use wiremock::matchers::{body_string, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn status(code: u16, error_code: Option<&str>) -> StatsError {
    StatsError::Status {
        status: code,
        reason: "why".into(),
        code: error_code.map(str::to_string),
    }
}

async fn pod_answering(template: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/activity/q-1/cancel"))
        .and(query_param("tenant", "pokehouse"))
        .respond_with(template)
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn posts_the_cancel_to_the_pod_with_the_tenant_and_the_bearer() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/activity/q-1/cancel"))
        .and(query_param("tenant", "pokehouse"))
        .and(header("authorization", "Bearer mon-token"))
        .and(body_string(""))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "api": "v1", "pod": "dp-0", "query_id": "q-1", "tenant": "pokehouse",
            "state": "running", "cancelled": true, "added_later": 1
        })))
        .expect(1)
        .mount(&server)
        .await;
    let got = StatsEndpoint::new(server.uri())
        .with_monitoring_token(Some("mon-token".into()))
        .v1_cancel_statement("q-1", "pokehouse")
        .await
        .unwrap();
    assert!(got.body.cancelled);
    assert_eq!(got.body.state, "running");
    assert_eq!(got.envelope.pod.as_deref(), Some("dp-0"));
}

#[tokio::test]
async fn an_id_and_tenant_cannot_change_the_path_or_query_they_are_put_in() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/activity/a%2Fb%3Fc/cancel"))
        .and(query_param("tenant", "poke house&x=1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "query_id": "a/b?c", "tenant": "poke house&x=1", "state": "queued", "cancelled": true
        })))
        .expect(1)
        .mount(&server)
        .await;
    let got = StatsEndpoint::new(server.uri())
        .v1_cancel_statement("a/b?c", "poke house&x=1")
        .await
        .unwrap();
    assert_eq!(got.body.query_id, "a/b?c");
}

/// Each answer in the engine's table reads back as the refusal the staff route
/// words, over a real HTTP round trip and not a hand-built error.
#[tokio::test]
async fn each_engine_answer_reads_back_as_its_refusal() {
    let not_found =
        serde_json::json!({"error": {"code": "not_found", "message": "no such statement"}});
    let denied = serde_json::json!({"error": {"code": "cancel_disabled", "message": "no token"}});
    let cases = [
        (404, Some(not_found), CancelRefusal::NotRunning),
        (404, None, CancelRefusal::NoRoute),
        (405, None, CancelRefusal::NoRoute),
        (403, Some(denied), CancelRefusal::CancelOff),
        (401, None, CancelRefusal::TokenRejected),
        (503, None, CancelRefusal::ControlPod),
        (500, None, CancelRefusal::Other),
    ];
    for (code, body, expected) in cases {
        let template = match &body {
            Some(b) => ResponseTemplate::new(code).set_body_json(b),
            None => ResponseTemplate::new(code),
        };
        let server = pod_answering(template).await;
        let err = StatsEndpoint::new(server.uri())
            .v1_cancel_statement("q-1", "pokehouse")
            .await
            .unwrap_err();
        assert_eq!(refusal(&err), expected, "HTTP {code} {body:?}");
    }
}

#[tokio::test]
async fn a_pod_nobody_answers_for_is_unreachable() {
    let err = StatsEndpoint::new("http://127.0.0.1:1")
        .v1_cancel_statement("q-1", "pokehouse")
        .await
        .unwrap_err();
    assert_eq!(refusal(&err), CancelRefusal::Unreachable);
}

#[test]
fn a_404_is_told_apart_by_whether_it_carries_a_v1_error_code() {
    assert_eq!(
        refusal(&status(404, Some("not_found"))),
        CancelRefusal::NotRunning
    );
    assert_eq!(refusal(&status(404, None)), CancelRefusal::NoRoute);
}

#[test]
fn an_unreadable_answer_is_not_a_refusal_by_the_pod() {
    assert_eq!(
        refusal(&StatsError::Decode("eof".into())),
        CancelRefusal::Unreachable
    );
}

proptest! {
    /// Over every HTTP status and either shape of body, the refusal follows the
    /// table: the five named statuses, with 404 split on the error code, and
    /// everything else `Other`. Nothing named is ever read as `Other`, and
    /// nothing unnamed as a named refusal.
    #[test]
    fn every_status_is_exactly_one_refusal(code in 100u16..600, error_code in proptest::option::of("[a-z_]{1,12}")) {
        let got = refusal(&status(code, error_code.as_deref()));
        let expected = match (code, error_code.is_some()) {
            (404, true) => CancelRefusal::NotRunning,
            (404, false) | (405, _) => CancelRefusal::NoRoute,
            (403, _) => CancelRefusal::CancelOff,
            (401, _) => CancelRefusal::TokenRejected,
            (503, _) => CancelRefusal::ControlPod,
            _ => CancelRefusal::Other,
        };
        prop_assert_eq!(got, expected);
    }
}
