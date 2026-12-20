//! The functions kill switches at the admission stage: a stopped org, or an
//! app whose own functions are paused, is refused before anything is read, and each door renders the refusal in its own
//! contract (a `503` with `Retry-After` on the route, a message on the queue).

use axum::http::{StatusCode, header};
use entity::apps;
use oxy_feature_flags::{PAUSE_APP_FUNCTIONS, PAUSE_APP_WEBHOOKS};
use uuid::Uuid;

use chrono::{Duration, Utc};
use oxy_custom_apps_runtime::function_pauses::PauseTrigger;
use oxy_custom_apps_runtime::function_trigger::QueuedTrigger;

use super::pauses::{pause_trigger, refuse_a_paused_app, refuse_a_paused_function};
use super::{Door, Held, PAUSED_CODE, PrepareError, refuse_a_stopped_org};
use crate::kill_switch::{RETRY_AFTER_SECS, fake::Stopped};

fn app_of(org_id: Uuid) -> apps::Model {
    let now = chrono::Utc::now().fixed_offset();
    serde_json::from_value(serde_json::json!({
        "id": Uuid::new_v4(),
        "slug": "x",
        "name": "X",
        "org_id": org_id,
        "project_id": Uuid::nil(),
        "branch": "main",
        "source_repo": "",
        "status": "created",
        "source_type": "s3",
        "source_config": {},
        "visibility": "org",
        "require_second_person_to_promote": false,
        "created_at": now,
        "updated_at": now,
    }))
    .expect("an app row")
}

#[test]
fn a_stopped_org_is_refused_and_every_other_org_is_admitted() {
    let (stopped, other) = (Uuid::new_v4(), Uuid::new_v4());
    let flags = Stopped {
        switch: PAUSE_APP_FUNCTIONS,
        orgs: vec![stopped],
    };
    assert!(matches!(
        refuse_a_stopped_org(&flags, &app_of(stopped)),
        Err(PrepareError::Held(Held::Paused))
    ));
    assert!(refuse_a_stopped_org(&flags, &app_of(other)).is_ok());
}

#[test]
fn the_webhook_switch_does_not_stop_functions() {
    let org = Uuid::new_v4();
    let flags = Stopped {
        switch: PAUSE_APP_WEBHOOKS,
        orgs: vec![org],
    };
    assert!(refuse_a_stopped_org(&flags, &app_of(org)).is_ok());
}

#[tokio::test]
async fn the_route_answers_503_with_retry_after_and_a_stable_name() {
    let response = PrepareError::Held(Held::Paused).into_response("f");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.headers().get(header::RETRY_AFTER).unwrap(),
        &RETRY_AFTER_SECS.to_string()
    );
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["error"], PAUSED_CODE);
}

#[test]
fn the_queue_records_why_the_run_did_not_happen() {
    let message = PrepareError::Held(Held::Paused).into_message("f");
    assert!(message.contains("paused"), "{message}");
}

#[test]
fn a_paused_app_is_refused_and_an_unpaused_one_admitted() {
    let mut app = app_of(Uuid::new_v4());
    let now = Utc::now();
    assert!(refuse_a_paused_app(&app, now).is_ok());
    app.functions_paused = true;
    assert!(matches!(
        refuse_a_paused_app(&app, now),
        Err(PrepareError::Held(Held::AppPaused))
    ));
}

fn note(until: Option<&str>) -> serde_json::Value {
    serde_json::json!({ "scope": "all", "reason": "r", "by": "a", "at": "2026-12-01T00:00:00Z",
                        "until": until })
}

#[test]
fn an_app_switch_whose_note_has_expired_admits_and_one_without_a_note_holds() {
    let mut app = app_of(Uuid::new_v4());
    app.functions_paused = true;
    let now = Utc::now();
    // No note (an older build, or `-F paused=true`): held.
    assert!(refuse_a_paused_app(&app, now).is_err());
    let until = (now + Duration::minutes(10)).to_rfc3339();
    app.function_pauses = serde_json::json!({ "*": note(Some(&until)) });
    assert!(refuse_a_paused_app(&app, now).is_err());
    assert!(refuse_a_paused_app(&app, now + Duration::minutes(10)).is_ok());
}

#[test]
fn a_paused_function_is_refused_and_its_siblings_admitted() {
    let mut app = app_of(Uuid::new_v4());
    app.function_pauses = serde_json::json!({ "sync": note(None) });
    let now = Utc::now();
    assert!(matches!(
        refuse_a_paused_function(&app, "sync", PauseTrigger::Other, now),
        Err(PrepareError::Held(Held::FunctionPaused))
    ));
    assert!(refuse_a_paused_function(&app, "other", PauseTrigger::Other, now).is_ok());
    // The app-level switch is a separate door.
    assert!(refuse_a_paused_app(&app, now).is_ok());
}

#[test]
fn an_expired_function_pause_admits() {
    let mut app = app_of(Uuid::new_v4());
    let now = Utc::now();
    let until = (now + Duration::minutes(1)).to_rfc3339();
    app.function_pauses = serde_json::json!({ "sync": note(Some(&until)) });
    assert!(refuse_a_paused_function(&app, "sync", PauseTrigger::Other, now).is_err());
    assert!(
        refuse_a_paused_function(
            &app,
            "sync",
            PauseTrigger::Other,
            now + Duration::minutes(1)
        )
        .is_ok()
    );
}

#[test]
fn a_schedule_scope_holds_a_cron_fire_and_nothing_else() {
    let mut app = app_of(Uuid::new_v4());
    let mut entry = note(None);
    entry["scope"] = "schedule".into();
    app.function_pauses = serde_json::json!({ "sync": entry });
    let now = Utc::now();
    let cron = pause_trigger(&Door::Queued {
        trigger: QueuedTrigger::Cron,
    });
    assert!(matches!(
        refuse_a_paused_function(&app, "sync", cron, now),
        Err(PrepareError::Held(Held::FunctionPaused))
    ));
    for trigger in [
        QueuedTrigger::ScheduleNow,
        QueuedTrigger::Manual,
        QueuedTrigger::Webhook,
        QueuedTrigger::Event,
        QueuedTrigger::Task,
        QueuedTrigger::Call,
    ] {
        let t = pause_trigger(&Door::Queued { trigger });
        assert!(
            refuse_a_paused_function(&app, "sync", t, now).is_ok(),
            "{trigger:?}"
        );
    }
}

#[tokio::test]
async fn a_paused_function_answers_503_with_retry_after_and_names_the_function() {
    let response = PrepareError::Held(Held::FunctionPaused).into_response("f");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(response.headers().contains_key(header::RETRY_AFTER));
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["error"], PAUSED_CODE);
    assert_eq!(
        body["message"],
        "an Oxygen operator has paused this function; nothing ran. Try again later"
    );
    let message = PrepareError::Held(Held::FunctionPaused).into_message("f");
    assert!(message.contains("this function"), "{message}");
}

#[tokio::test]
async fn a_paused_app_answers_like_a_paused_org_but_names_the_app() {
    let response = PrepareError::Held(Held::AppPaused).into_response("f");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.headers().get(header::RETRY_AFTER).unwrap(),
        &RETRY_AFTER_SECS.to_string()
    );
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["error"], PAUSED_CODE);
    let message = PrepareError::Held(Held::AppPaused).into_message("f");
    assert!(message.contains("this app's functions"), "{message}");
}
