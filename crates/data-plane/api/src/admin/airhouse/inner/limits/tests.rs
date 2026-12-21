use super::*;
use proptest::prelude::*;
use serde_json::json;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn err_cases() -> Vec<(LimitsError, u16, &'static str)> {
    vec![
        (
            LimitsError::Invalid("max_result_rows must be at most 5 (got 6)".into()),
            400,
            "max_result_rows must be at most 5",
        ),
        (
            LimitsError::TenantUnknown("no such tenant: acme".into()),
            404,
            "no such tenant: acme",
        ),
        (
            LimitsError::NoRoute,
            501,
            "This Airhouse version has no per-tenant limits.",
        ),
        (LimitsError::Unauthorized, 502, "AIRHOUSE_ADMIN_TOKEN"),
        (LimitsError::Forbidden, 502, "AIRHOUSE_ADMIN_TOKEN"),
        (
            LimitsError::Upstream("Airhouse answered 500".into()),
            502,
            "Airhouse answered 500",
        ),
    ]
}

#[test]
fn each_failure_has_its_status_and_words() {
    for (err, code, words) in err_cases() {
        let (status, message) = answer_for(&err);
        assert_eq!(status.as_u16(), code, "{err:?}");
        assert!(message.contains(words), "{err:?}: {message}");
    }
}

#[test]
fn an_old_engine_is_never_a_bad_value_or_a_dead_one() {
    let (old, _) = answer_for(&LimitsError::NoRoute);
    let (bad, _) = answer_for(&LimitsError::Invalid("x".into()));
    let (down, _) = answer_for(&LimitsError::Upstream("x".into()));
    assert_eq!(old, StatusCode::NOT_IMPLEMENTED);
    assert!(old != bad && old != down && bad != down);
}

const DOCUMENTED: [StatusCode; 4] = [
    StatusCode::BAD_REQUEST,
    StatusCode::NOT_FOUND,
    StatusCode::NOT_IMPLEMENTED,
    StatusCode::BAD_GATEWAY,
];

proptest! {
    /// Whatever the engine answers, through the real classifier, the status is
    /// one of the documented four, the message says something, and nothing is
    /// a 500.
    #[test]
    fn every_engine_answer_ends_as_a_documented_status(
        status in prop_oneof![
            prop::sample::select(vec![200u16, 201, 400, 401, 403, 404, 405, 429, 500, 502, 503]),
            100u16..=599,
        ],
        body in prop_oneof![
            Just(String::new()),
            Just(r#"{"error":"no such tenant: acme"}"#.to_string()),
            ".{0,200}",
        ],
    ) {
        let err = ::airhouse::admin::limits::refusal(status, &body);
        let (code, message) = answer_for(&err);
        prop_assert!(DOCUMENTED.contains(&code), "{code} for {status} {body:?}");
        prop_assert!(!message.is_empty());
    }
}

#[test]
fn a_tenant_row_decides_the_lookup() {
    assert_eq!(
        tenant_of_row(Some(("oxy-ws-a".into(), TenantStatus::Active))).unwrap(),
        "oxy-ws-a"
    );
    // A tenant whose last provision failed still has limits to read.
    assert_eq!(
        tenant_of_row(Some(("oxy-ws-a".into(), TenantStatus::Failed))).unwrap(),
        "oxy-ws-a"
    );
    assert_eq!(tenant_of_row(None).unwrap_err().0, StatusCode::NOT_FOUND);
    assert_eq!(
        tenant_of_row(Some(("oxy-ws-a".into(), TenantStatus::PendingDelete)))
            .unwrap_err()
            .0,
        StatusCode::CONFLICT
    );
}

#[test]
fn the_put_body_refuses_an_unknown_limit() {
    let ok: LimitsBody =
        serde_json::from_value(json!({"max_concurrent_queries": 3, "max_result_rows": null}))
            .unwrap();
    assert_eq!(ok.max_concurrent_queries, Some(3));
    assert_eq!(ok.max_result_rows, None);
    let empty: LimitsBody = serde_json::from_value(json!({})).unwrap();
    assert_eq!(LimitOverrides::from(empty), LimitOverrides::default());
    for bad in [
        json!({"qpm": 5}),
        json!({"max_concurrent_queries": 1, "extra": 1}),
    ] {
        assert!(serde_json::from_value::<LimitsBody>(bad).is_err());
    }
    assert!(serde_json::from_value::<LimitsBody>(json!({"max_result_rows": "9"})).is_err());
}

fn limits_json(over: serde_json::Value) -> serde_json::Value {
    json!({
        "tenant": "acme",
        "override": over,
        "default": {"max_concurrent_queries": 16, "query_timeout_secs": 300, "max_result_rows": 10_000_000},
        "ceiling": {"max_concurrent_queries": 256, "query_timeout_secs": 300, "max_result_rows": 10_000_000},
        "effective": {"max_concurrent_queries": 2, "query_timeout_secs": 300, "max_result_rows": 10_000_000},
        "updated_at": "2026-12-20T09:30:00Z"
    })
}

#[tokio::test]
async fn a_replace_reads_the_old_override_then_puts_the_new_one() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/admin/v1/tenants/acme/limits"))
        .respond_with(ResponseTemplate::new(200).set_body_json(limits_json(
            json!({"max_concurrent_queries": 8, "query_timeout_secs": null, "max_result_rows": null}),
        )))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/admin/v1/tenants/acme/limits"))
        .and(body_json(json!({
            "max_concurrent_queries": 2, "query_timeout_secs": null, "max_result_rows": null
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(limits_json(
            json!({"max_concurrent_queries": 2, "query_timeout_secs": null, "max_result_rows": null}),
        )))
        .expect(1)
        .mount(&server)
        .await;
    let client = AirhouseAdminClient::new(server.uri(), "tok");
    let change = replace_limits(
        &client,
        "acme",
        LimitOverrides {
            max_concurrent_queries: Some(2),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(change.previous.max_concurrent_queries, Some(8));
    assert_eq!(change.now.overrides.max_concurrent_queries, Some(2));
}

/// On an engine with no limits route the read is refused first, so nothing is
/// put and the answer is the 501 the console shows as "no per-tenant limits".
#[tokio::test]
async fn an_old_engine_is_refused_at_the_read_and_nothing_is_put() {
    let server = MockServer::start().await;
    let client = AirhouseAdminClient::new(server.uri(), "tok");
    let (status, message) = replace_limits(&client, "acme", LimitOverrides::default())
        .await
        .unwrap_err();
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
    assert!(message.contains("no per-tenant limits"), "{message}");
    let seen = server.received_requests().await.unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method.as_str(), "GET");
}

#[tokio::test]
async fn the_engines_own_400_reaches_the_caller_as_a_400_with_its_words() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(limits_json(json!({}))))
        .mount(&server)
        .await;
    let msg = "query_timeout_secs must be at most 300, this deployment's own limit (got 301)";
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "error": msg })))
        .mount(&server)
        .await;
    let client = AirhouseAdminClient::new(server.uri(), "tok");
    let (status, message) = replace_limits(
        &client,
        "acme",
        LimitOverrides {
            query_timeout_secs: Some(301),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(message, msg);
}

#[tokio::test]
async fn a_read_maps_each_engine_answer() {
    for (engine, want) in [
        (
            ResponseTemplate::new(404).set_body_json(json!({"error": "no such tenant: acme"})),
            404,
        ),
        (ResponseTemplate::new(404), 501),
        (ResponseTemplate::new(405), 501),
        (ResponseTemplate::new(401), 502),
        (ResponseTemplate::new(500), 502),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(engine)
            .mount(&server)
            .await;
        let client = AirhouseAdminClient::new(server.uri(), "tok");
        let (status, _) = read_limits(&client, "acme").await.unwrap_err();
        assert_eq!(status.as_u16(), want);
    }
}

#[tokio::test]
async fn a_dead_engine_is_a_502_not_a_500() {
    // A port that was free a moment ago and has no listener: refused at once.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let uri = format!("http://127.0.0.1:{port}");
    let client = AirhouseAdminClient::new(uri, "tok");
    let (status, message) = read_limits(&client, "acme").await.unwrap_err();
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(message.starts_with("Could not reach Airhouse"), "{message}");
}
