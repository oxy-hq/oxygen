//! `POST <app-base>/__oxy/survey` — one answer to an in-app survey.
//!
//! Dispatched inside the app's own gate, like the beacon: whoever can open the
//! app can answer, and the server stamps who they are. The answer is recorded
//! as a platform event, `oxy-survey`, through the same usage queue as the
//! beacon's events (`tracking::queue_event`), so it lands where an app's usage
//! does (Postgres, or the workspace's Airhouse once its usage has moved there)
//! with the same retention, and the Activity tab's event reads already reach it.
//!
//! **Free text is stored.** A text question's answer is what the person typed
//! in reply to a question the app asked: up to 1,000 characters, kept as typed,
//! behind the same gate as every usage row. The platform does not pattern-match
//! it for personal data; that would be a promise it could not keep.

use std::time::Duration;

use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use oxy_surface_core::rate_limit::Deferred;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::replay::screens::Screens;

/// The event name an answer is recorded under. Platform-reserved (`oxy-`).
pub const SURVEY_EVENT: &str = "oxy-survey";
pub const MAX_BODY_BYTES: usize = 16 * 1024;
const MAX_ANSWERS: usize = 10;
const MAX_TEXT: usize = 1_000;
const MAX_ID: usize = 64;
/// Answers per `(viewer, app)` per minute. A person answers a few at most.
const RATE_PER_MIN: u64 = 20;
const RATE_WINDOW: Duration = Duration::from_secs(60);

static LIMITER: Deferred = Deferred::new(&oxy_platform::ProcessPlatformDb);

/// Who answered, resolved by the serve path behind the app's gate.
pub struct SurveyOrigin {
    pub app_id: Uuid,
    pub user_id: Uuid,
    pub user_email: String,
    pub environment: String,
    /// The app's base path and the serving build's `insights.screenParams`:
    /// an answer's screen is kept by the same rule as a recording's
    /// (`crate::replay::screens`).
    pub base_path: String,
    pub screen_params: Vec<String>,
    /// The app's slug, so a page opened on the org subdomain (`/a/<slug>/...`)
    /// names the same screen as on the app's base, as a recording's does.
    pub app_slug: String,
}

impl SurveyOrigin {
    fn screens(&self) -> Screens<'_> {
        Screens::new(&self.base_path, &self.screen_params).with_app_slug(&self.app_slug)
    }
}

#[derive(Debug, Deserialize)]
struct Answer {
    #[serde(default)]
    v: u32,
    survey: String,
    #[serde(default)]
    answers: Map<String, Value>,
    #[serde(default)]
    dismissed: bool,
    #[serde(default)]
    path: String,
    #[serde(default)]
    rid: String,
}

fn is_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_ID
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// One answer value: a number from a scale, a thumbs boolean, a choice or a
/// typed text. Anything else is refused.
fn value_of(v: &Value) -> Option<Value> {
    match v {
        Value::Number(n) if n.as_f64().is_some_and(|f| (0.0..=10.0).contains(&f)) => {
            Some(v.clone())
        }
        Value::Bool(_) => Some(v.clone()),
        Value::String(s) => Some(Value::String(s.chars().take(MAX_TEXT).collect())),
        _ => None,
    }
}

/// The payload to record, or the status to answer with. Pure.
pub(super) fn admit(body: &[u8], screens: &Screens<'_>) -> Result<Value, StatusCode> {
    if body.len() > MAX_BODY_BYTES {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let a: Answer = serde_json::from_slice(body).map_err(|_| StatusCode::BAD_REQUEST)?;
    if a.v != 1 || !is_id(&a.survey) || a.answers.len() > MAX_ANSWERS {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut answers = Map::new();
    for (key, value) in &a.answers {
        if !is_id(key) {
            return Err(StatusCode::BAD_REQUEST);
        }
        answers.insert(key.clone(), value_of(value).ok_or(StatusCode::BAD_REQUEST)?);
    }
    let rid = Uuid::parse_str(&a.rid)
        .map(|u| u.to_string())
        .unwrap_or_default();
    let path = if a.path.is_empty() {
        String::new()
    } else {
        screens.of(&a.path)
    };
    Ok(json!({
        "survey": a.survey,
        "answers": answers,
        "dismissed": a.dismissed,
        "path": path,
        "recordingId": rid,
    }))
}

pub async fn handle(
    origin: SurveyOrigin,
    headers: &HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let screens = origin.screens();
    let payload = match admit(&body, &screens) {
        Ok(p) => p,
        Err(status) => return status.into_response(),
    };
    if LIMITER.over(
        format!("survey:{}:{}", origin.user_id, origin.app_id),
        RATE_PER_MIN,
        RATE_WINDOW,
    ) {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    }
    let session_id =
        oxy_custom_apps::tracking::session_id_from_headers(headers).unwrap_or_else(Uuid::new_v4);
    oxy_custom_apps::tracking::queue_event(
        origin.app_id,
        origin.user_id,
        origin.user_email,
        session_id,
        SURVEY_EVENT.to_string(),
        payload,
        origin.environment,
    );
    StatusCode::NO_CONTENT.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(v: Value) -> Vec<u8> {
        serde_json::to_vec(&v).unwrap()
    }

    fn plain(body: &[u8]) -> Result<Value, StatusCode> {
        admit(body, &Screens::new("/", &[]))
    }

    #[test]
    fn a_screen_parameter_the_build_names_stays_on_the_answers_screen() {
        let params = vec!["module".to_string()];
        let screens = Screens::new("/customer-apps/acme/ops/", &params);
        let p = admit(
            &body(json!({ "v": 1, "survey": "s", "path": "/?module=tasks&id=9" })),
            &screens,
        )
        .unwrap();
        assert_eq!(p["path"], "/?module=tasks");
    }

    #[test]
    fn an_answer_from_the_org_subdomain_names_the_apps_screen() {
        let origin = SurveyOrigin {
            app_id: Uuid::nil(),
            user_id: Uuid::nil(),
            user_email: String::new(),
            environment: "production".to_string(),
            base_path: "/customer-apps/acme/store-ops/".to_string(),
            screen_params: Vec::new(),
            app_slug: "store-ops".to_string(),
        };
        let p = admit(
            &body(json!({ "v": 1, "survey": "s", "path": "/a/store-ops/checklists?id=9" })),
            &origin.screens(),
        )
        .unwrap();
        assert_eq!(p["path"], "/checklists");
    }

    #[test]
    fn an_answer_is_recorded_as_given_minus_the_query() {
        let p = plain(&body(json!({
            "v": 1, "survey": "checklist-ease", "answers": { "ease": 4, "why": "slow photos", "liked": true },
            "path": "/checklists?id=9", "rid": Uuid::nil().to_string()
        })))
        .unwrap();
        assert_eq!(p["answers"]["ease"], 4);
        assert_eq!(p["answers"]["why"], "slow photos");
        assert_eq!(p["path"], "/checklists");
        assert_eq!(p["recordingId"], Uuid::nil().to_string());
        assert_eq!(p["dismissed"], false);
    }

    #[test]
    fn a_malformed_answer_is_refused() {
        let bad = |v: Value| plain(&body(v)).unwrap_err();
        assert_eq!(
            bad(json!({ "v": 1, "survey": "../x" })),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            bad(json!({ "v": 2, "survey": "s" })),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            bad(json!({ "v": 1, "survey": "s", "answers": { "q": 11 } })),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            bad(json!({ "v": 1, "survey": "s", "answers": { "q": { "nested": 1 } } })),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            bad(json!({ "v": 1, "survey": "s", "answers": { "q q": 1 } })),
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn long_text_is_cut_and_a_bad_recording_id_is_dropped() {
        let p = plain(&body(
            json!({ "v": 1, "survey": "s", "answers": { "t": "x".repeat(5000) }, "rid": "nope" }),
        ))
        .unwrap();
        assert_eq!(p["answers"]["t"].as_str().unwrap().len(), MAX_TEXT);
        assert_eq!(p["recordingId"], "");
    }
}
