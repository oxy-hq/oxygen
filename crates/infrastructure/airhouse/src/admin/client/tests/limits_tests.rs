//! `tenant_limits` and `set_tenant_limits`: each engine answer is one typed
//! outcome, and the `PUT` body is exactly the engine's shape.

use serde_json::json;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::super::*;
use crate::admin::limits::{LimitOverrides, LimitsError};

fn limits_json() -> serde_json::Value {
    json!({
        "tenant": "acme",
        "override": {"max_concurrent_queries": 1, "query_timeout_secs": null, "max_result_rows": null},
        "default": {"max_concurrent_queries": 16, "query_timeout_secs": 300, "max_result_rows": 10_000_000},
        "ceiling": {"max_concurrent_queries": 256, "query_timeout_secs": 300, "max_result_rows": 10_000_000},
        "effective": {"max_concurrent_queries": 1, "query_timeout_secs": 300, "max_result_rows": 10_000_000},
        "updated_at": "2026-12-20T09:30:00Z"
    })
}

async fn serve(
    m: &str,
    status: u16,
    body: Option<serde_json::Value>,
) -> (MockServer, AirhouseAdminClient) {
    let server = MockServer::start().await;
    let mut t = ResponseTemplate::new(status);
    if let Some(b) = body {
        t = t.set_body_json(b);
    }
    Mock::given(method(m))
        .and(path("/admin/v1/tenants/acme/limits"))
        .respond_with(t)
        .mount(&server)
        .await;
    let client = AirhouseAdminClient::new(server.uri(), "tok");
    (server, client)
}

fn one() -> LimitOverrides {
    LimitOverrides {
        max_concurrent_queries: Some(1),
        ..Default::default()
    }
}

#[tokio::test]
async fn get_reads_the_override_the_default_and_the_effective_value() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/admin/v1/tenants/acme/limits"))
        .and(header("authorization", "Bearer tok"))
        .respond_with(ResponseTemplate::new(200).set_body_json(limits_json()))
        .expect(1)
        .mount(&server)
        .await;
    let l = AirhouseAdminClient::new(server.uri(), "tok")
        .tenant_limits("acme")
        .await
        .unwrap();
    assert_eq!(l.overrides, one());
    assert_eq!(l.default.max_concurrent_queries, Some(16));
    assert_eq!(l.effective.max_concurrent_queries, Some(1));
}

#[tokio::test]
async fn put_sends_exactly_the_three_engine_keys_and_nulls_clear() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/admin/v1/tenants/acme/limits"))
        .and(header("authorization", "Bearer tok"))
        .and(body_json(json!({
            "max_concurrent_queries": 1,
            "query_timeout_secs": null,
            "max_result_rows": 500
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(limits_json()))
        .expect(1)
        .mount(&server)
        .await;
    let o = LimitOverrides {
        max_concurrent_queries: Some(1),
        query_timeout_secs: None,
        max_result_rows: Some(500),
    };
    AirhouseAdminClient::new(server.uri(), "tok")
        .set_tenant_limits("acme", &o)
        .await
        .unwrap();
    // The captured request is the proof: no key the engine would refuse.
    let sent: serde_json::Value = server.received_requests().await.unwrap()[0]
        .body_json()
        .unwrap();
    let mut keys: Vec<_> = sent.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "max_concurrent_queries",
            "max_result_rows",
            "query_timeout_secs"
        ]
    );
}

#[tokio::test]
async fn clearing_everything_sends_all_nulls() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/admin/v1/tenants/acme/limits"))
        .and(body_json(json!({
            "max_concurrent_queries": null,
            "query_timeout_secs": null,
            "max_result_rows": null
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(limits_json()))
        .expect(1)
        .mount(&server)
        .await;
    AirhouseAdminClient::new(server.uri(), "tok")
        .set_tenant_limits("acme", &LimitOverrides::default())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_value_out_of_bounds_never_leaves_oxy() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(200).set_body_json(limits_json()))
        .expect(0)
        .mount(&server)
        .await;
    let o = LimitOverrides {
        query_timeout_secs: Some(86_401),
        ..Default::default()
    };
    let err = AirhouseAdminClient::new(server.uri(), "tok")
        .set_tenant_limits("acme", &o)
        .await
        .unwrap_err();
    assert_eq!(
        err,
        LimitsError::Invalid("query_timeout_secs must be at most 86400 (got 86401)".into())
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_engines_400_message_comes_through_when_it_knows_better() {
    // The deployment's own ceiling is below Oxy's bound: only the engine knows.
    let msg = "max_result_rows must be at most 5000, this deployment's own limit (got 9000); an override can lower a limit but not raise it past that";
    let (_s, client) = serve("PUT", 400, Some(json!({ "error": msg }))).await;
    let o = LimitOverrides {
        max_result_rows: Some(9000),
        ..Default::default()
    };
    assert_eq!(
        client.set_tenant_limits("acme", &o).await.unwrap_err(),
        LimitsError::Invalid(msg.into())
    );
}

#[tokio::test]
async fn a_404_with_the_engines_error_body_is_an_unknown_tenant() {
    let (_s, client) = serve("GET", 404, Some(json!({"error": "no such tenant: acme"}))).await;
    assert_eq!(
        client.tenant_limits("acme").await.unwrap_err(),
        LimitsError::TenantUnknown("no such tenant: acme".into())
    );
    let (_s, client) = serve("PUT", 404, Some(json!({"error": "no such tenant: acme"}))).await;
    assert!(matches!(
        client.set_tenant_limits("acme", &one()).await.unwrap_err(),
        LimitsError::TenantUnknown(_)
    ));
}

#[tokio::test]
async fn a_404_with_no_body_is_an_engine_without_the_route() {
    // wiremock answers an unmatched path exactly so: 404, empty body.
    let server = MockServer::start().await;
    let client = AirhouseAdminClient::new(server.uri(), "tok");
    assert_eq!(
        client.tenant_limits("acme").await.unwrap_err(),
        LimitsError::NoRoute
    );
    assert_eq!(
        client.set_tenant_limits("acme", &one()).await.unwrap_err(),
        LimitsError::NoRoute
    );
}

#[tokio::test]
async fn a_405_is_an_engine_without_the_route() {
    let (_s, client) = serve("GET", 405, None).await;
    assert_eq!(
        client.tenant_limits("acme").await.unwrap_err(),
        LimitsError::NoRoute
    );
    let (_s, client) = serve("PUT", 405, None).await;
    assert_eq!(
        client.set_tenant_limits("acme", &one()).await.unwrap_err(),
        LimitsError::NoRoute
    );
}

#[tokio::test]
async fn a_refused_token_is_told_apart() {
    let (_s, client) = serve("GET", 401, Some(json!({"error": "unauthorized"}))).await;
    assert_eq!(
        client.tenant_limits("acme").await.unwrap_err(),
        LimitsError::Unauthorized
    );
    let (_s, client) = serve("GET", 403, None).await;
    assert_eq!(
        client.tenant_limits("acme").await.unwrap_err(),
        LimitsError::Forbidden
    );
}

#[tokio::test]
async fn a_server_error_is_upstream_with_its_words() {
    let (_s, client) = serve("PUT", 500, Some(json!({"error": "database error"}))).await;
    assert_eq!(
        client.set_tenant_limits("acme", &one()).await.unwrap_err(),
        LimitsError::Upstream("Airhouse answered 500: database error".into())
    );
}

#[tokio::test]
async fn a_200_that_is_not_limits_is_upstream() {
    let (_s, client) = serve("GET", 200, Some(json!({"hello": "world"}))).await;
    assert!(matches!(
        client.tenant_limits("acme").await.unwrap_err(),
        LimitsError::Upstream(_)
    ));
}

#[tokio::test]
async fn an_engine_that_is_down_is_upstream() {
    // A port that was free a moment ago and has no listener: refused at once.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let uri = format!("http://127.0.0.1:{port}");
    let client = AirhouseAdminClient::new(uri, "tok");
    assert!(matches!(
        client.tenant_limits("acme").await.unwrap_err(),
        LimitsError::Upstream(_)
    ));
}
