//! Public webhook receivers for custom-app functions. Mounted on the public seam
//! (outside the auth stack): the sender is proven by an HMAC the platform
//! verifies, not by a session.

pub mod app_function;
pub mod app_function_env;
mod strikes;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

/// The org's webhook kill switch (`oxy_feature_flags::PAUSE_APP_WEBHOOKS`,
/// [`crate::kill_switch`]), read as soon as a delivery's app is found: before
/// its build, its secret or the queue is touched, so a flood at a stopped org
/// costs two indexed reads. The answer is a `503` ([`answer`] adds
/// `Retry-After`), which providers retry, so no event is lost while it is on.
/// A `5xx` is never a strike against the sender (`strikes`).
pub(crate) fn refuse_a_stopped_org(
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
    Ok(())
}

/// A delivery's response. The kill switch is the only `503` a delivery
/// produces, so a `503` carries its `Retry-After`.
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

    use super::{answer, refuse_a_stopped_org};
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
        let refused = refuse_a_stopped_org(&flags, &app_of(org)).unwrap_err();
        assert_eq!(refused.0, StatusCode::SERVICE_UNAVAILABLE);
        let response = answer(Err(refused));
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(response.headers().contains_key(header::RETRY_AFTER));
        assert!(
            refuse_a_stopped_org(&flags, &app_of(Uuid::new_v4())).is_ok(),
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
        assert!(refuse_a_stopped_org(&flags, &app_of(org)).is_ok());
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
