//! Public webhook receivers for custom-app functions. Mounted on the public seam
//! (outside the auth stack): the sender is proven by an HMAC the platform
//! verifies, not by a session.

pub mod app_function;
pub mod app_function_env;
mod strikes;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use oxy_custom_apps_runtime::function_pauses::{FunctionPauses, PauseTrigger};

/// The org's webhook kill switch (`oxy_feature_flags::PAUSE_APP_WEBHOOKS`,
/// [`crate::kill_switch`]) and the app's own functions switch
/// (`apps.functions_paused`), read as soon as a delivery's app is found:
/// before its build, its secret or the queue is touched, so a flood at a
/// stopped org costs two indexed reads. The answer is a `503` ([`answer`]
/// adds `Retry-After`), which providers retry, so no event is lost while
/// either is on. A paused app's delivery is refused here rather than queued,
/// because its queued run would be refused at admission and a refused run is
/// not retried. A `5xx` is never a strike against the sender (`strikes`).
pub(crate) fn refuse_while_paused(
    flags: &dyn oxy_shared::feature_flags::FeatureFlags,
    app: &entity::apps::Model,
) -> Result<(), (StatusCode, String)> {
    if crate::kill_switch::stops(flags, oxy_feature_flags::PAUSE_APP_WEBHOOKS, app.org_id) {
        tracing::warn!(app = %app.id, org = %app.org_id, "app webhook refused: the org's webhooks are paused");
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "webhook intake for this organization is paused by an Oxygen operator; retry later"
                .to_string(),
        ));
    }
    let pauses = FunctionPauses::from_json(&app.function_pauses);
    if pauses.app_paused(app.functions_paused, Utc::now()) {
        tracing::warn!(app = %app.id, org = %app.org_id, "app webhook refused: the app's functions are paused");
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "this app's functions are paused by an Oxygen operator; retry later".to_string(),
        ));
    }
    Ok(())
}

/// One function's own pause (`apps.function_pauses`, scope `all`; a `schedule`
/// scope holds only a cron fire, which a delivery is not), read once the
/// delivery names a function the app has, so a `503` here tells a stranger
/// nothing the `404` would not. Refused before anything is queued, as the
/// app's switch is.
pub(crate) fn refuse_while_function_paused(
    app: &entity::apps::Model,
    function: &str,
) -> Result<(), (StatusCode, String)> {
    let pauses = FunctionPauses::from_json(&app.function_pauses);
    if pauses
        .function_pause(function, PauseTrigger::Other, Utc::now())
        .is_some()
    {
        tracing::warn!(app = %app.id, org = %app.org_id, function, "app webhook refused: the function is paused");
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "this function is paused by an Oxygen operator; retry later".to_string(),
        ));
    }
    Ok(())
}

/// A delivery's response. The pause switches are the only `503` a delivery
/// produces, so a `503` carries their `Retry-After`.
pub(crate) fn answer(outcome: Result<StatusCode, (StatusCode, String)>) -> Response {
    match outcome {
        Err((StatusCode::SERVICE_UNAVAILABLE, message)) => crate::kill_switch::with_retry_after(
            (StatusCode::SERVICE_UNAVAILABLE, message).into_response(),
        ),
        outcome => outcome.into_response(),
    }
}

#[cfg(test)]
mod kill_switch_tests {
    use axum::http::{StatusCode, header};
    use oxy_feature_flags::{PAUSE_APP_FUNCTIONS, PAUSE_APP_WEBHOOKS};
    use uuid::Uuid;

    use super::{answer, refuse_while_paused};
    use crate::kill_switch::fake::Stopped;

    fn app_of(org_id: Uuid) -> entity::apps::Model {
        let now = chrono::Utc::now().fixed_offset();
        serde_json::from_value(serde_json::json!({
            "id": Uuid::new_v4(), "slug": "x", "name": "X", "org_id": org_id,
            "project_id": Uuid::nil(), "branch": "main", "source_repo": "",
            "status": "created", "source_type": "s3", "source_config": {},
            "visibility": "org", "require_second_person_to_promote": false,
            "created_at": now, "updated_at": now,
        }))
        .expect("an app row")
    }

    #[test]
    fn a_stopped_orgs_delivery_is_a_503_that_says_when_to_retry() {
        let org = Uuid::new_v4();
        let flags = Stopped {
            switch: PAUSE_APP_WEBHOOKS,
            orgs: vec![org],
        };
        let refused = refuse_while_paused(&flags, &app_of(org)).unwrap_err();
        assert_eq!(refused.0, StatusCode::SERVICE_UNAVAILABLE);
        let response = answer(Err(refused));
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(response.headers().contains_key(header::RETRY_AFTER));
        assert!(
            refuse_while_paused(&flags, &app_of(Uuid::new_v4())).is_ok(),
            "another org's deliveries are taken"
        );
    }

    #[test]
    fn the_functions_switch_does_not_stop_intake() {
        let org = Uuid::new_v4();
        let flags = Stopped {
            switch: PAUSE_APP_FUNCTIONS,
            orgs: vec![org],
        };
        assert!(refuse_while_paused(&flags, &app_of(org)).is_ok());
    }

    #[test]
    fn a_paused_apps_delivery_is_a_503_and_its_siblings_are_taken() {
        let org = Uuid::new_v4();
        let nothing_stopped = Stopped {
            switch: PAUSE_APP_WEBHOOKS,
            orgs: vec![],
        };
        let mut paused = app_of(org);
        paused.functions_paused = true;
        let refused = refuse_while_paused(&nothing_stopped, &paused).unwrap_err();
        assert_eq!(refused.0, StatusCode::SERVICE_UNAVAILABLE);
        assert!(refused.1.contains("this app's functions"), "{}", refused.1);
        assert!(
            answer(Err(refused))
                .headers()
                .contains_key(header::RETRY_AFTER)
        );
        assert!(
            refuse_while_paused(&nothing_stopped, &app_of(org)).is_ok(),
            "another app of the same org is taken"
        );
    }

    #[test]
    fn a_paused_functions_delivery_is_a_503_but_a_schedule_only_pause_takes_it() {
        use super::refuse_while_function_paused;
        let mut app = app_of(Uuid::new_v4());
        let lapsed = (chrono::Utc::now() - chrono::Duration::minutes(1)).to_rfc3339();
        app.function_pauses = serde_json::json!({
            "held": { "scope": "all", "reason": "r", "by": "a", "at": "2026-12-20T03:00:00Z" },
            "cron-only": { "scope": "schedule", "reason": "r", "by": "a", "at": "2026-12-20T03:00:00Z" },
            "lapsed": { "scope": "all", "reason": "r", "by": "a", "at": "2026-12-20T03:00:00Z",
                        "until": lapsed },
        });
        let refused = refuse_while_function_paused(&app, "held").unwrap_err();
        assert_eq!(refused.0, StatusCode::SERVICE_UNAVAILABLE);
        assert!(refused.1.contains("this function"), "{}", refused.1);
        assert!(
            answer(Err(refused))
                .headers()
                .contains_key(header::RETRY_AFTER)
        );
        assert!(refuse_while_function_paused(&app, "cron-only").is_ok());
        assert!(refuse_while_function_paused(&app, "lapsed").is_ok());
        assert!(refuse_while_function_paused(&app, "other").is_ok());
    }

    #[test]
    fn an_expired_app_note_opens_the_apps_intake() {
        let nothing_stopped = Stopped {
            switch: PAUSE_APP_WEBHOOKS,
            orgs: vec![],
        };
        let mut app = app_of(Uuid::new_v4());
        app.functions_paused = true;
        let lapsed = (chrono::Utc::now() - chrono::Duration::minutes(1)).to_rfc3339();
        app.function_pauses = serde_json::json!({
            "*": { "scope": "all", "reason": "r", "by": "a", "at": "2026-12-20T03:00:00Z",
                   "until": lapsed },
        });
        assert!(refuse_while_paused(&nothing_stopped, &app).is_ok());
    }

    #[test]
    fn every_other_answer_is_unchanged() {
        for outcome in [
            Ok(StatusCode::ACCEPTED),
            Err((StatusCode::NOT_FOUND, "no such webhook".to_string())),
            Err((StatusCode::INTERNAL_SERVER_ERROR, "x".to_string())),
        ] {
            let response = answer(outcome);
            assert!(!response.headers().contains_key(header::RETRY_AFTER));
        }
    }
}
