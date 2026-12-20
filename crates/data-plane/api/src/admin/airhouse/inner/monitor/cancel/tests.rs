use super::*;
use proptest::prelude::*;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn req(tenant: &str, pod: &str) -> CancelRequest {
    CancelRequest {
        tenant: tenant.into(),
        pod: pod.into(),
    }
}

fn status_err(status: u16, code: Option<&str>) -> StatsError {
    StatsError::Status {
        status,
        reason: "r".into(),
        code: code.map(str::to_string),
    }
}

/// The documented set. A status outside it is an undocumented answer.
const DOCUMENTED: [StatusCode; 4] = [
    StatusCode::NOT_FOUND,
    StatusCode::CONFLICT,
    StatusCode::NOT_IMPLEMENTED,
    StatusCode::BAD_GATEWAY,
];

#[test]
fn each_engine_answer_has_its_status_and_words() {
    let cases = [
        (status_err(404, Some("not_found")), 404, "no longer running"),
        (status_err(403, None), 409, "AIRHOUSE_MONITORING_TOKEN"),
        (status_err(404, None), 501, "cannot cancel"),
        (status_err(405, None), 501, "cannot cancel"),
        (
            status_err(401, None),
            502,
            "rejected Oxy's monitoring token",
        ),
        (status_err(503, None), 502, "control-plane pod"),
        (status_err(500, None), 502, "Could not cancel"),
        (StatsError::Unreachable("refused".into()), 502, "refused"),
        (StatsError::Decode("eof".into()), 502, "Could not cancel"),
    ];
    for (err, code, words) in cases {
        let (status, message) = answer_for(&err);
        assert_eq!(status.as_u16(), code, "{err}");
        assert!(message.contains(words), "{err}: {message}");
    }
}

#[test]
fn a_cancel_that_is_off_says_what_to_set() {
    let (_, message) = answer_for(&status_err(403, None));
    assert!(message.contains("data-plane pods and on Oxy"), "{message}");
}

proptest! {
    /// Whatever the engine answers, the status is one of the four documented
    /// ones, the message is never empty, and no failure is a 500.
    #[test]
    fn every_engine_answer_maps_to_one_documented_status(
        code in 100u16..600,
        error_code in proptest::option::of("[a-z_]{1,12}"),
        text in ".{0,40}",
    ) {
        for err in [
            status_err(code, error_code.as_deref()),
            StatsError::Unreachable(text.clone()),
            StatsError::Decode(text.clone()),
        ] {
            let (status, message) = answer_for(&err);
            prop_assert!(DOCUMENTED.contains(&status), "{status} for {err}");
            prop_assert!(!message.is_empty());
        }
    }
}

#[test]
fn a_request_is_checked_before_anything_is_called() {
    let ok = check("q-1", &req("pokehouse", "10.0.0.7:8080")).unwrap();
    assert_eq!(ok, "10.0.0.7:8080".parse().unwrap());
    for (id, tenant, pod) in [
        ("", "t", "10.0.0.7:8080"),
        (&"x".repeat(129), "t", "10.0.0.7:8080"),
        ("q", "", "10.0.0.7:8080"),
        ("q", &"t".repeat(129), "10.0.0.7:8080"),
        ("q", "t", "pod-0"),
        ("q", "t", "http://evil.example/"),
        ("q", "t", "10.0.0.7"),
    ] {
        let (status, _) = check(id, &req(tenant, pod)).unwrap_err();
        assert_eq!(status, StatusCode::BAD_REQUEST, "{id:?} {tenant:?} {pod:?}");
    }
}

async fn pod(template: ResponseTemplate) -> (MockServer, StatsEndpoint) {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/activity/q-1/cancel"))
        .and(query_param("tenant", "pokehouse"))
        .respond_with(template)
        .mount(&server)
        .await;
    let endpoint = StatsEndpoint::new(server.uri());
    (server, endpoint)
}

#[tokio::test]
async fn a_delivered_cancel_names_the_statement_and_its_state() {
    let (_server, endpoint) = pod(ResponseTemplate::new(200).set_body_json(serde_json::json!({
        "query_id": "q-1", "tenant": "pokehouse", "state": "waiting", "cancelled": true
    })))
    .await;
    let done = cancel_on(&endpoint, "10.0.0.7:8080", "q-1", "pokehouse")
        .await
        .unwrap();
    assert_eq!(
        done,
        Cancelled {
            query_id: "q-1".into(),
            tenant: "pokehouse".into(),
            pod: "10.0.0.7:8080".into(),
            state: "waiting".into()
        }
    );
}

/// A 200 that does not say `cancelled: true` is not a cancel, whatever else it says.
#[tokio::test]
async fn a_200_that_did_not_deliver_is_not_reported_as_delivered() {
    let (_server, endpoint) = pod(ResponseTemplate::new(200).set_body_json(serde_json::json!({
        "query_id": "q-1", "tenant": "pokehouse", "state": "running", "cancelled": false
    })))
    .await;
    let (status, _) = cancel_on(&endpoint, "p", "q-1", "pokehouse")
        .await
        .unwrap_err();
    assert_eq!(status, StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn each_engine_http_answer_reaches_the_caller_as_its_status() {
    let coded = serde_json::json!({"error": {"code": "not_found", "message": "gone"}});
    for (http, body, expected) in [
        (404, Some(coded), StatusCode::NOT_FOUND),
        (404, None, StatusCode::NOT_IMPLEMENTED),
        (405, None, StatusCode::NOT_IMPLEMENTED),
        (403, None, StatusCode::CONFLICT),
        (401, None, StatusCode::BAD_GATEWAY),
        (503, None, StatusCode::BAD_GATEWAY),
    ] {
        let template = match &body {
            Some(b) => ResponseTemplate::new(http).set_body_json(b),
            None => ResponseTemplate::new(http),
        };
        let (_server, endpoint) = pod(template).await;
        let (status, _) = cancel_on(&endpoint, "p", "q-1", "pokehouse")
            .await
            .unwrap_err();
        assert_eq!(status, expected, "engine answered {http}");
    }
}

#[tokio::test]
async fn a_pod_that_is_down_is_a_502_not_a_500() {
    let endpoint = StatsEndpoint::new("http://127.0.0.1:1");
    let (status, message) = cancel_on(&endpoint, "p", "q-1", "pokehouse")
        .await
        .unwrap_err();
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(message.contains("Could not cancel"), "{message}");
}

#[tokio::test]
async fn an_address_outside_the_pools_is_refused_before_any_call() {
    // No pool is configured, so no address is a current pod.
    let ctx = Ctx {
        cp: StatsEndpoint::new("http://127.0.0.1:1"),
        pools: Vec::new(),
    };
    assert!(!is_current_pod(&ctx, "10.9.9.9:8080".parse().unwrap()).await);
}

#[tokio::test]
async fn an_address_the_pool_resolves_to_is_a_current_pod() {
    use ::airhouse::stats::data_planes::DataPlanePool;
    let ctx = Ctx {
        cp: StatsEndpoint::new("http://127.0.0.1:1"),
        pools: vec![DataPlanePool {
            name: "serving".into(),
            host: "127.0.0.1:8080".into(),
        }],
    };
    assert!(is_current_pod(&ctx, "127.0.0.1:8080".parse().unwrap()).await);
    assert!(!is_current_pod(&ctx, "127.0.0.1:8081".parse().unwrap()).await);
}

/// The pod gate: an address the pools do not resolve to is never called, even
/// when something answers there. Mutating the gate away makes this call out.
#[tokio::test]
async fn a_pod_outside_the_pool_is_refused_without_a_request_to_it() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let pod: SocketAddr = server.address().to_owned();
    let ctx = Ctx {
        cp: StatsEndpoint::new("http://127.0.0.1:1"),
        pools: Vec::new(),
    };
    let err = cancel_in(&ctx, pod, "q-1", "acme").await.unwrap_err();
    assert_eq!(err.0, StatusCode::NOT_FOUND);
    assert!(server.received_requests().await.unwrap().is_empty());
}
