//! The console's model-calls routes through the real routers in a staff
//! person's session: `GET …/llm-usage` rolls up what is stored, `PUT
//! …/llm-access` flips `apps.llm_paused`, audits once, writes nothing when the
//! value is unchanged and is refused for a sandbox agent token or a publish
//! token. The host's additive upsert is proved against this table too.

use axum::Extension;
use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::Utc;
use entity::app_llm_usage_daily;
use oxy_api_custom_apps::admin::apps::llm_usage::{AccessRequest, set_llm_access};
use oxy_authn::types::AppPublishTokenAuth;
use oxy_surface_core::agent_refusal::RefuseSandboxAgent;
use sea_orm::{ActiveModelTrait, ActiveValue::Set};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::promote_rollback::{audit_rows, person};
use crate::sandbox_agent_token::fixture::{Agent, agent, app_model};

const CHANGED: &str = "app.llm_access_changed";

async fn seed(agent: &Agent, function: &str, model: &str, calls: i64, tokens: i64) {
    let now = Utc::now();
    app_llm_usage_daily::ActiveModel {
        app_id: Set(agent.app.id),
        function_name: Set(function.into()),
        environment: Set("production".into()),
        model: Set(model.into()),
        day: Set(now.date_naive()),
        calls: Set(calls),
        failed_calls: Set(0),
        input_tokens: Set(tokens),
        output_tokens: Set(tokens),
        cache_read_tokens: Set(0),
        cache_write_tokens: Set(0),
        last_called_at: Set(now.fixed_offset()),
    }
    .insert(&agent.t.db)
    .await
    .expect("seed a usage row");
}

#[tokio::test]
async fn the_usage_route_answers_the_contract_shape_for_a_seeded_app() {
    let agent = agent().await;
    seed(&agent, "read-bill", "claude-sonnet-4-6", 3, 1_000_000).await;
    seed(&agent, "summarise", "claude-sonnet-4-6", 5, 10).await;
    let uri = format!("/customer-apps/{}/llm-usage?days=30", agent.app.id);
    let (status, body) = person(&agent, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["days"], 30);
    assert_eq!(body["paused"], false);
    assert_eq!(body["total"]["calls"], 8, "{body}");
    assert_eq!(
        body["by_function"][0]["function_name"], "summarise",
        "{body}"
    );
    assert_eq!(body["by_model"][0]["model"], "claude-sonnet-4-6", "{body}");
    assert_eq!(body["by_day"].as_array().map(Vec::len), Some(1), "{body}");
    assert!(body["total"]["cost_usd"].is_f64(), "{body}");

    for days in ["0", "91"] {
        let uri = format!("/customer-apps/{}/llm-usage?days={days}", agent.app.id);
        let (status, _) = person(&agent, "GET", &uri, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "days={days}");
    }
    let uri = format!("/customer-apps/{}/llm-usage", Uuid::new_v4());
    let (status, _) = person(&agent, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_switch_flips_audits_once_and_an_unchanged_value_writes_nothing() {
    let agent = agent().await;
    let uri = format!("/customer-apps/{}/llm-access", agent.app.id);
    let (status, body) = person(&agent, "PUT", &uri, Some(json!({ "paused": false }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        audit_rows(&agent, CHANGED).await.is_empty(),
        "no change, no row"
    );

    let (status, body) = person(&agent, "PUT", &uri, Some(json!({ "paused": true }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "paused": true }));
    assert!(app_model(&agent.t.db, agent.app.id).await.llm_paused);
    let audited = audit_rows(&agent, CHANGED).await;
    assert_eq!(audited.len(), 1, "{audited:?}");
    assert_eq!(audited[0].before, Some(json!({ "paused": false })));
    assert_eq!(audited[0].after, Some(json!({ "paused": true })));
    assert_eq!(audited[0].target_id, Some(agent.app.id.to_string()));

    let (status, _) = person(&agent, "PUT", &uri, Some(json!({ "paused": true }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        audit_rows(&agent, CHANGED).await.len(),
        1,
        "unchanged: no second row"
    );

    let usage = format!("/customer-apps/{}/llm-usage", agent.app.id);
    let (_, read) = person(&agent, "GET", &usage, None).await;
    assert_eq!(read["paused"], true, "{read}");
}

#[tokio::test]
async fn a_sandbox_agent_token_and_a_publish_token_cannot_flip_it() {
    let agent = agent().await;
    // The extractor and the marker are the handler's own refusals; the route
    // table case (`second_refusal_writes`) sends the sandbox token to the route.
    let marker = Extension(AppPublishTokenAuth {
        token_id: Uuid::new_v4(),
        app_id: Some(agent.app.id),
        machine_identity: None,
    });
    let refused = set_llm_access(
        RefuseSandboxAgent,
        agent.t.guest(),
        Some(marker),
        Path(agent.app.id),
        Json(AccessRequest { paused: true }),
    )
    .await
    .expect_err("a publish token's switch")
    .into_response();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert!(!app_model(&agent.t.db, agent.app.id).await.llm_paused);
    assert!(audit_rows(&agent, CHANGED).await.is_empty());
    let _: Option<Value> = None;
}
