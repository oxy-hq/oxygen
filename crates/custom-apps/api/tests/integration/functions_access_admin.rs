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
    FUNCTION_ACCESS_CHANGED, FUNCTIONS_ACCESS_CHANGED, FunctionsAccessRequest, set_functions_access,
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
    assert_eq!(
        body,
        json!({ "paused": false, "pause": null, "functions": {} })
    );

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
    assert_eq!(body["paused"], true);
    assert_eq!(body["pause"]["scope"], "all");
    assert!(app_model(&agent.t.db, agent.app.id).await.functions_paused);
    let audited = audit_rows(&agent, FUNCTIONS_ACCESS_CHANGED).await;
    assert_eq!(audited.len(), 1, "{audited:?}");
    assert_eq!(
        audited[0].before,
        Some(json!({ "paused": false, "reason": null, "until": null }))
    );
    assert_eq!(
        audited[0].after,
        Some(json!({ "paused": true, "reason": "", "until": null }))
    );
    assert_eq!(audited[0].target_id, Some(agent.app.id.to_string()));

    let (status, _) = person(&agent, "PUT", &uri, Some(json!({ "paused": true }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        audit_rows(&agent, FUNCTIONS_ACCESS_CHANGED).await.len(),
        1,
        "unchanged: no second row"
    );
    let (_, read) = person(&agent, "GET", &uri, None).await;
    assert_eq!(read["paused"], true);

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
        Json(FunctionsAccessRequest {
            paused: true,
            ..Default::default()
        }),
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

#[tokio::test]
async fn a_function_pause_needs_a_reason_keeps_its_scope_audits_once_and_clears() {
    let agent = agent().await;
    let app = agent.app.id;
    let uri = format!("/customer-apps/{app}/functions-access/sync-menu");
    let app_uri = format!("/customer-apps/{app}/functions-access");

    let (status, body) = person(&agent, "PUT", &uri, Some(json!({ "paused": true }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "reason_required");
    let long = "x".repeat(501);
    let (status, body) = person(
        &agent,
        "PUT",
        &uri,
        Some(json!({ "paused": true, "reason": long })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "reason_too_long");
    let past = (chrono::Utc::now() - chrono::Duration::minutes(1)).to_rfc3339();
    let (status, body) = person(
        &agent,
        "PUT",
        &uri,
        Some(json!({ "paused": true, "reason": "r", "until": past })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "until_in_past");
    let bad = format!("/customer-apps/{app}/functions-access/Not_A_Name");
    let (status, body) = person(
        &agent,
        "PUT",
        &bad,
        Some(json!({ "paused": true, "reason": "r" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "invalid_function_name");
    assert!(
        audit_rows(&agent, FUNCTION_ACCESS_CHANGED).await.is_empty(),
        "a refusal writes nothing"
    );

    let pause = json!({ "paused": true, "scope": "schedule", "reason": "bad feed" });
    let (status, body) = person(&agent, "PUT", &uri, Some(pause.clone())).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["paused"], false, "the app itself is not paused");
    assert_eq!(body["functions"]["sync-menu"]["scope"], "schedule");
    assert_eq!(body["functions"]["sync-menu"]["reason"], "bad feed");
    let row = app_model(&agent.t.db, app).await;
    assert!(!row.functions_paused);
    assert!(row.function_pauses.get("sync-menu").is_some());
    let audited = audit_rows(&agent, FUNCTION_ACCESS_CHANGED).await;
    assert_eq!(audited.len(), 1, "{audited:?}");
    assert_eq!(audited[0].target_id, Some(app.to_string()));
    assert_eq!(audited[0].before.as_ref().unwrap()["function"], "sync-menu");
    assert_eq!(
        audited[0].after.as_ref().unwrap()["pause"]["reason"],
        "bad feed"
    );

    // The same request again changes nothing.
    let (status, _) = person(&agent, "PUT", &uri, Some(pause)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(audit_rows(&agent, FUNCTION_ACCESS_CHANGED).await.len(), 1);

    // The list and the single-app body count it.
    let (_, detail) = person(&agent, "GET", &format!("/customer-apps/{app}"), None).await;
    assert_eq!(detail["paused_functions"], 1, "{detail}");
    assert_eq!(detail["functions_paused"], false);
    let (_, read) = person(&agent, "GET", &app_uri, None).await;
    assert_eq!(
        read["functions"]["sync-menu"]["by"],
        body["functions"]["sync-menu"]["by"]
    );

    let (status, body) = person(&agent, "PUT", &uri, Some(json!({ "paused": false }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["functions"], json!({}));
    assert_eq!(audit_rows(&agent, FUNCTION_ACCESS_CHANGED).await.len(), 2);
    let (_, detail) = person(&agent, "GET", &format!("/customer-apps/{app}"), None).await;
    assert_eq!(detail["paused_functions"], 0);
}

#[tokio::test]
async fn the_app_switch_keeps_a_reason_and_an_until_and_resuming_drops_the_note() {
    let agent = agent().await;
    let uri = format!("/customer-apps/{}/functions-access", agent.app.id);
    let until = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    let (status, body) = person(
        &agent,
        "PUT",
        &uri,
        Some(json!({ "paused": true, "reason": "incident 42", "until": until })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["pause"]["reason"], "incident 42");
    assert!(body["pause"]["until"].is_string());
    let (_, detail) = person(
        &agent,
        "GET",
        &format!("/customer-apps/{}", agent.app.id),
        None,
    )
    .await;
    assert_eq!(detail["functions_paused"], true, "{detail}");

    let (_, body) = person(&agent, "PUT", &uri, Some(json!({ "paused": false }))).await;
    assert_eq!(
        body,
        json!({ "paused": false, "pause": null, "functions": {} })
    );
    assert_eq!(audit_rows(&agent, FUNCTIONS_ACCESS_CHANGED).await.len(), 2);
}

/// Two operators pausing two different functions of one app at the same
/// moment both land: the read and the write share one locked transaction.
/// (Without the row lock each reads the map, adds its own entry and writes
/// the whole map back, so one entry can be lost; the interleaving is a race,
/// so this is a guard that fails often, not always, on the unlocked code.)
#[tokio::test]
async fn two_operators_pausing_two_functions_at_once_both_land() {
    let agent = agent().await;
    let app = agent.app.id;
    let one = format!("/customer-apps/{app}/functions-access/alpha");
    let two = format!("/customer-apps/{app}/functions-access/beta");
    let body = json!({ "paused": true, "reason": "both" });
    for round in 0..8 {
        let (a, b) = tokio::join!(
            person(&agent, "PUT", &one, Some(body.clone())),
            person(&agent, "PUT", &two, Some(body.clone())),
        );
        assert_eq!(a.0, StatusCode::OK, "{round}: {}", a.1);
        assert_eq!(b.0, StatusCode::OK, "{round}: {}", b.1);
        let row = app_model(&agent.t.db, app).await;
        assert!(
            row.function_pauses.get("alpha").is_some(),
            "{round}: lost alpha"
        );
        assert!(
            row.function_pauses.get("beta").is_some(),
            "{round}: lost beta"
        );
        for uri in [&one, &two] {
            let (status, _) = person(&agent, "PUT", uri, Some(json!({ "paused": false }))).await;
            assert_eq!(status, StatusCode::OK);
        }
    }
}

/// Store `app` as an app-level pause leaves it once its hour has passed: the
/// switch still on, beside a note whose `until` is behind us.
async fn store_an_app_pause_that_ran_out(db: &sea_orm::DatabaseConnection, app: Uuid) {
    use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait};
    let at = chrono::Utc::now() - chrono::Duration::hours(2);
    let mut row: entity::apps::ActiveModel = entity::apps::Entity::find_by_id(app)
        .one(db)
        .await
        .unwrap()
        .unwrap()
        .into();
    row.functions_paused = Set(true);
    row.function_pauses = Set(json!({ "*": {
        "scope": "all", "reason": "incident 42", "by": "ana@oxy.tech",
        "at": at.to_rfc3339(), "until": (at + chrono::Duration::hours(1)).to_rfc3339(),
    }}));
    row.update(db).await.unwrap();
}

/// An app pause whose time ran out stays over after a later write. Pausing or
/// resuming one function drops the expired note from the map; the switch the
/// note kept open is stored off in the same write, or the whole app would
/// answer 503 again with no note and no end.
#[tokio::test]
async fn an_app_pause_that_ran_out_stays_over_after_a_function_is_paused() {
    let agent = agent().await;
    let app = agent.app.id;
    let app_uri = format!("/customer-apps/{app}/functions-access");
    store_an_app_pause_that_ran_out(&agent.t.db, app).await;
    let (_, read) = person(&agent, "GET", &app_uri, None).await;
    assert_eq!(read["paused"], false, "ran out an hour ago: {read}");

    let uri = format!("/customer-apps/{app}/functions-access/sync-menu");
    let pause = json!({ "paused": true, "reason": "bad feed" });
    let (status, body) = person(&agent, "PUT", &uri, Some(pause)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["paused"], false, "{body}");
    assert_eq!(body["pause"], json!(null));
    let row = app_model(&agent.t.db, app).await;
    assert!(!row.functions_paused, "the switch is stored off");
    assert!(row.function_pauses.get("*").is_none());
    assert!(row.function_pauses.get("sync-menu").is_some());
    let (_, detail) = person(&agent, "GET", &format!("/customer-apps/{app}"), None).await;
    assert_eq!(detail["functions_paused"], false, "{detail}");
}

/// Resuming an app whose pause already ran out stores the switch off, so a
/// reader of the switch alone (an older build) agrees the app runs.
#[tokio::test]
async fn resuming_an_app_whose_pause_ran_out_stores_the_switch_off() {
    let agent = agent().await;
    let app = agent.app.id;
    store_an_app_pause_that_ran_out(&agent.t.db, app).await;
    let uri = format!("/customer-apps/{app}/functions-access");
    let (status, body) = person(&agent, "PUT", &uri, Some(json!({ "paused": false }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({ "paused": false, "pause": null, "functions": {} })
    );
    let row = app_model(&agent.t.db, app).await;
    assert!(!row.functions_paused);
    assert_eq!(row.function_pauses, json!({}));
}
