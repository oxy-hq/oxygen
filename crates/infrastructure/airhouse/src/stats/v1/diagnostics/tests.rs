use super::*;
use proptest::prelude::*;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn status(code: u16, error_code: Option<&str>) -> StatsError {
    StatsError::Status {
        status: code,
        reason: "why".into(),
        code: error_code.map(str::to_string),
    }
}

fn on_body() -> serde_json::Value {
    serde_json::json!({
        "api": "v1", "pod": "dp-0", "tenant": "acme", "active": true,
        "types": ["http", "ducklake_metadata"],
        "started_at": "2026-12-21T09:10:00.000Z", "until": "2026-12-21T09:15:00.000Z",
        "remaining_seconds": 212, "entries_emitted": 1840, "entries_dropped": 0, "added_later": 1
    })
}

#[tokio::test]
async fn reads_the_switch_with_the_tenant_encoded_and_the_bearer() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/diagnostics/a%2Fb"))
        .and(header("authorization", "Bearer tok"))
        .respond_with(ResponseTemplate::new(200).set_body_json(on_body()))
        .expect(1)
        .mount(&server)
        .await;
    let got = StatsEndpoint::new(server.uri())
        .with_monitoring_token(Some("tok".into()))
        .v1_diagnosis("a/b")
        .await
        .unwrap();
    assert!(got.body.active);
    assert_eq!(got.body.remaining_seconds, Some(212));
    assert_eq!(got.body.types, ["http", "ducklake_metadata"]);
    assert_eq!(got.envelope.pod.as_deref(), Some("dp-0"));
}

#[tokio::test]
async fn switching_on_posts_the_minutes_and_off_deletes() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/diagnostics/acme"))
        .and(body_json(serde_json::json!({"minutes": 7})))
        .respond_with(ResponseTemplate::new(200).set_body_json(on_body()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/diagnostics/acme"))
        .and(body_json(serde_json::json!({})))
        .respond_with(ResponseTemplate::new(200).set_body_json(on_body()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/v1/diagnostics/acme"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"tenant": "acme", "active": false})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let pod = StatsEndpoint::new(server.uri());
    assert!(
        pod.v1_diagnosis_on("acme", Some(7))
            .await
            .unwrap()
            .body
            .active
    );
    assert!(pod.v1_diagnosis_on("acme", None).await.unwrap().body.active);
    let off = pod.v1_diagnosis_off("acme").await.unwrap();
    assert!(!off.body.active);
    assert_eq!(off.body.until, None, "an absent time stays absent");
    assert_eq!(off.body.remaining_seconds, None);
}

#[test]
fn a_wrong_type_in_the_body_drops_that_field_and_not_the_answer() {
    let got: DiagnosisBody = serde_json::from_value(serde_json::json!({
        "tenant": "acme", "active": true, "until": 5, "remaining_seconds": "soon",
        "types": "http", "entries_emitted": -1, "entries_dropped": 3
    }))
    .unwrap();
    assert!(got.active);
    assert_eq!(got.until, None);
    assert_eq!(got.remaining_seconds, None);
    assert!(got.types.is_empty());
    assert_eq!(got.entries_emitted, None);
    assert_eq!(got.entries_dropped, Some(3));
}

#[tokio::test]
async fn each_engine_answer_reads_back_as_its_refusal() {
    let coded =
        serde_json::json!({"error": {"code": "not_found", "message": "no such tenant instance"}});
    let cases = [
        (404, Some(coded), DiagnosisRefusal::NoInstance),
        (404, None, DiagnosisRefusal::NoRoute),
        (405, None, DiagnosisRefusal::NoRoute),
        (403, None, DiagnosisRefusal::NoToken),
        (401, None, DiagnosisRefusal::TokenRejected),
        (503, None, DiagnosisRefusal::NotAvailable),
        (400, None, DiagnosisRefusal::BadRequest),
        (500, None, DiagnosisRefusal::Other),
    ];
    for (code, body, expected) in cases {
        let server = MockServer::start().await;
        let template = match &body {
            Some(b) => ResponseTemplate::new(code).set_body_json(b),
            None => ResponseTemplate::new(code),
        };
        Mock::given(method("POST"))
            .and(path("/api/v1/diagnostics/acme"))
            .respond_with(template)
            .mount(&server)
            .await;
        let err = StatsEndpoint::new(server.uri())
            .v1_diagnosis_on("acme", None)
            .await
            .unwrap_err();
        assert_eq!(diagnosis_refusal(&err), expected, "HTTP {code} {body:?}");
    }
}

#[tokio::test]
async fn a_pod_nobody_answers_for_is_unreachable() {
    let err = StatsEndpoint::new("http://127.0.0.1:1")
        .v1_diagnosis("acme")
        .await
        .unwrap_err();
    assert_eq!(diagnosis_refusal(&err), DiagnosisRefusal::Unreachable);
}

proptest! {
    /// Every HTTP status, with either shape of body, is exactly one refusal, and a
    /// status that is not in the table is never read as one that is.
    #[test]
    fn every_status_is_exactly_one_refusal(code in 100u16..600, error_code in proptest::option::of("[a-z_]{1,12}")) {
        let got = diagnosis_refusal(&status(code, error_code.as_deref()));
        let expected = match code {
            404 if error_code.as_deref() == Some("not_found") => DiagnosisRefusal::NoInstance,
            404 | 405 => DiagnosisRefusal::NoRoute,
            403 => DiagnosisRefusal::NoToken,
            401 => DiagnosisRefusal::TokenRejected,
            503 => DiagnosisRefusal::NotAvailable,
            400 => DiagnosisRefusal::BadRequest,
            _ => DiagnosisRefusal::Other,
        };
        prop_assert_eq!(got, expected);
    }
}
