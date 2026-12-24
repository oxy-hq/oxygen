//! The maintenance calls against a mock engine: each body is exactly the engine's
//! shape, and each answer is one typed outcome.

use chrono::{Duration, Utc};
use serde_json::json;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::super::*;
use crate::admin::maintenance::{MaintenanceError, Pause};

const STATE: &str = "/admin/v1/tenants/acme/maintenance";
const RUN: &str = "/admin/v1/tenants/acme/maintenance/run";

fn paused_json() -> serde_json::Value {
    json!({
        "tenant": "acme",
        "paused": true,
        "reason": "incident 42",
        "paused_by": "ada@oxy.tech",
        "paused_at": "2026-12-23T09:30:00Z",
        "paused_until": "2099-01-01T00:00:00Z",
        "run_requested_at": null
    })
}

async fn answering(
    m: &str,
    p: &str,
    response: ResponseTemplate,
) -> (MockServer, AirhouseAdminClient) {
    let server = MockServer::start().await;
    Mock::given(method(m))
        .and(path(p))
        .and(header("authorization", "Bearer tok"))
        .respond_with(response)
        .expect(1)
        .mount(&server)
        .await;
    let client = AirhouseAdminClient::new(server.uri(), "tok");
    (server, client)
}

fn pause(reason: &str) -> Pause {
    Pause {
        reason: reason.into(),
        paused_by: "ada@oxy.tech".into(),
        paused_until: None,
    }
}

#[tokio::test]
async fn get_reads_the_state() {
    let ok = ResponseTemplate::new(200).set_body_json(paused_json());
    let (_server, client) = answering("GET", STATE, ok).await;
    let state = client.tenant_maintenance("acme").await.unwrap();
    assert!(state.paused);
    assert_eq!(state.reason.as_deref(), Some("incident 42"));
    assert_eq!(state.paused_by.as_deref(), Some("ada@oxy.tech"));
    assert_eq!(state.run_requested_at, None);
}

#[tokio::test]
async fn a_pause_with_no_end_leaves_paused_until_out() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path(STATE))
        .and(body_json(json!({
            "paused": true,
            "reason": "incident 42",
            "paused_by": "ada@oxy.tech"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(paused_json()))
        .expect(1)
        .mount(&server)
        .await;
    AirhouseAdminClient::new(server.uri(), "tok")
        .pause_tenant_maintenance("acme", pause("  incident 42 "))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_timed_pause_sends_its_end() {
    let until = Utc::now() + Duration::hours(2);
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path(STATE))
        .and(body_json(json!({
            "paused": true,
            "reason": "r",
            "paused_by": "ada@oxy.tech",
            "paused_until": until
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(paused_json()))
        .expect(1)
        .mount(&server)
        .await;
    let timed = Pause {
        paused_until: Some(until),
        ..pause("r")
    };
    AirhouseAdminClient::new(server.uri(), "tok")
        .pause_tenant_maintenance("acme", timed)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_bad_pause_never_leaves_oxy() {
    let server = MockServer::start().await;
    let client = AirhouseAdminClient::new(server.uri(), "tok");
    let past = Pause {
        paused_until: Some(Utc::now() - Duration::seconds(1)),
        ..pause("r")
    };
    for bad in [pause("   "), past] {
        let err = client
            .pause_tenant_maintenance("acme", bad)
            .await
            .unwrap_err();
        assert!(matches!(err, MaintenanceError::Invalid(_)), "{err:?}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn resume_sends_paused_false_and_nothing_else() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path(STATE))
        .and(body_json(json!({ "paused": false })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "tenant": "acme", "paused": false })),
        )
        .expect(1)
        .mount(&server)
        .await;
    let state = AirhouseAdminClient::new(server.uri(), "tok")
        .resume_tenant_maintenance("acme")
        .await
        .unwrap();
    assert!(!state.paused);
}

#[tokio::test]
async fn a_run_request_is_accepted_with_202() {
    let accepted = ResponseTemplate::new(202).set_body_json(json!({
        "tenant": "acme",
        "paused": false,
        "run_requested_at": "2026-12-23T09:30:00Z"
    }));
    let (_server, client) = answering("POST", RUN, accepted).await;
    let state = client.run_tenant_maintenance("acme").await.unwrap();
    assert_eq!(
        state.run_requested_at.as_deref(),
        Some("2026-12-23T09:30:00Z")
    );
}

#[tokio::test]
async fn a_run_on_a_paused_tenant_is_paused() {
    let conflict = ResponseTemplate::new(409)
        .set_body_json(json!({ "error": "maintenance for acme is paused" }));
    let (_server, client) = answering("POST", RUN, conflict).await;
    assert_eq!(
        client.run_tenant_maintenance("acme").await.unwrap_err(),
        MaintenanceError::Paused
    );
}

#[tokio::test]
async fn an_engine_without_the_route_is_told_from_an_unknown_tenant() {
    let (_old, client) = answering("GET", STATE, ResponseTemplate::new(404)).await;
    assert_eq!(
        client.tenant_maintenance("acme").await.unwrap_err(),
        MaintenanceError::NoRoute
    );
    let unknown =
        ResponseTemplate::new(404).set_body_json(json!({ "error": "no such tenant: acme" }));
    let (_new, client) = answering("GET", STATE, unknown).await;
    assert_eq!(
        client.tenant_maintenance("acme").await.unwrap_err(),
        MaintenanceError::TenantUnknown("no such tenant: acme".into())
    );
}

#[tokio::test]
async fn an_unreadable_answer_is_upstream() {
    let odd = ResponseTemplate::new(200).set_body_string("<html>");
    let (_server, client) = answering("GET", STATE, odd).await;
    let err = client.tenant_maintenance("acme").await.unwrap_err();
    assert!(matches!(err, MaintenanceError::Upstream(_)), "{err:?}");
}
