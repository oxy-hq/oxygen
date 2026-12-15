//! The console's functions switch through the real routers in a staff
//! person's session: `PUT …/functions-access` flips `apps.functions_paused`,
//! audits once, writes nothing when the value is unchanged, and `GET` reads it
//! back; a publish token cannot flip it. (The sandbox agent token is sent to
//! the route by `second_refusal_writes`; what the switch stops is in
//! `kill_switches`.)

use axum::Extension;
use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use oxy_api_custom_apps::admin::apps::functions_access::{
    FUNCTIONS_ACCESS_CHANGED, FunctionsAccessRequest, set_functions_access,
};
use oxy_authn::types::AppPublishTokenAuth;
use oxy_surface_core::agent_refusal::RefuseSandboxAgent;
use serde_json::json;
use uuid::Uuid;

use crate::promote_rollback::{audit_rows, person};
use crate::sandbox_agent_token::fixture::{agent, app_model};

#[tokio::test]
async fn the_functions_switch_flips_audits_once_and_reads_back() {
    let agent = agent().await;
    let uri = format!("/customer-apps/{}/functions-access", agent.app.id);
    let (status, body) = person(&agent, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "paused": false }));

    let (status, body) = person(&agent, "PUT", &uri, Some(json!({ "paused": false }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        audit_rows(&agent, FUNCTIONS_ACCESS_CHANGED)
            .await
            .is_empty(),
        "no change, no row"
    );

    let (status, body) = person(&agent, "PUT", &uri, Some(json!({ "paused": true }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "paused": true }));
    assert!(app_model(&agent.t.db, agent.app.id).await.functions_paused);
    let audited = audit_rows(&agent, FUNCTIONS_ACCESS_CHANGED).await;
    assert_eq!(audited.len(), 1, "{audited:?}");
    assert_eq!(audited[0].before, Some(json!({ "paused": false })));
    assert_eq!(audited[0].after, Some(json!({ "paused": true })));
    assert_eq!(audited[0].target_id, Some(agent.app.id.to_string()));

    let (status, _) = person(&agent, "PUT", &uri, Some(json!({ "paused": true }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        audit_rows(&agent, FUNCTIONS_ACCESS_CHANGED).await.len(),
        1,
        "unchanged: no second row"
    );
    let (_, read) = person(&agent, "GET", &uri, None).await;
    assert_eq!(read, json!({ "paused": true }));

    let missing = format!("/customer-apps/{}/functions-access", Uuid::new_v4());
    let (status, _) = person(&agent, "GET", &missing, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_publish_token_cannot_flip_the_functions_switch() {
    let agent = agent().await;
    let marker = Extension(AppPublishTokenAuth {
        token_id: Uuid::new_v4(),
        app_id: Some(agent.app.id),
        machine_identity: None,
    });
    let refused = set_functions_access(
        RefuseSandboxAgent,
        agent.t.guest(),
        Some(marker),
        Path(agent.app.id),
        Json(FunctionsAccessRequest { paused: true }),
    )
    .await
    .expect_err("a publish token's switch")
    .into_response();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert!(!app_model(&agent.t.db, agent.app.id).await.functions_paused);
    assert!(
        audit_rows(&agent, FUNCTIONS_ACCESS_CHANGED)
            .await
            .is_empty()
    );
}
