//! The functions kill switches at the admission stage: a stopped org, or an
//! app whose own functions are paused, is refused before anything is read, and each door renders the refusal in its own
//! contract (a `503` with `Retry-After` on the route, a message on the queue).

use axum::http::{StatusCode, header};
use entity::apps;
use oxy_feature_flags::{PAUSE_APP_FUNCTIONS, PAUSE_APP_WEBHOOKS};
use uuid::Uuid;

use super::{Held, PAUSED_CODE, PrepareError, refuse_a_paused_app, refuse_a_stopped_org};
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
    assert!(refuse_a_paused_app(&app).is_ok());
    app.functions_paused = true;
    assert!(matches!(
        refuse_a_paused_app(&app),
        Err(PrepareError::Held(Held::AppPaused))
    ));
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
