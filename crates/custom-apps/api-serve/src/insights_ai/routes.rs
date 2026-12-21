//! Asking for an insight, and reading the ones written.
//!
//! - `POST /customer-apps/{org}/{app}/insights/ai` — queue one: a session's
//!   notes (`{"kind": "session", "recordingId"}`), a digest of a window
//!   (`{"kind": "digest", "hours"}`) or an answer (`{"kind": "ask", "hours",
//!   "question"}`). `202` with the key to read it back by.
//! - `GET /customer-apps/{org}/{app}/insights/ai?kind=&key=&hours=` — the
//!   notes written, newest first. With no `key`, the latest of that kind; for
//!   a digest, `hours` keeps that window's only (a 24-hour digest is never
//!   shown as a 30-day one).
//!
//! Same gate as the recordings they describe (`replay::read`): app admins
//! only, sandbox agent tokens refused.

use axum::Json;
use axum::extract::{Path, Query};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::asking::queue_ask;
use super::task::{InsightsAiTask, Subject};
use crate::insights_http::error_response;
use crate::replay::environment::admitted_environment;
use crate::replay::read::admin_gate;
use crate::replay::read::insights_or_501;
use oxy_observability::{AppKey, InsightNoteQuery, ReplayQuery};

/// The digest cadence: a digest asked for twice in the same window is one run.
pub const DIGEST_WINDOW_SECS: i64 = 6 * 60 * 60;
const MAX_HOURS: u32 = 24 * 30;
const DEFAULT_HOURS: u32 = 24;
const MAX_QUESTION: usize = 500;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskBody {
    kind: String,
    recording_id: Option<String>,
    hours: Option<u32>,
    question: Option<String>,
    environment: Option<String>,
}

#[derive(Deserialize)]
pub struct NotesQuery {
    kind: String,
    key: Option<String>,
    environment: Option<String>,
    limit: Option<u32>,
    /// A digest's window: only digests of that many hours.
    hours: Option<u32>,
}

/// What a notes read is narrowed to: the key, and for a digest with `hours`
/// the end its key must have (`<window>-<hours>h`, [`Subject::key`]).
fn notes_filter(q: &NotesQuery) -> Result<(String, Option<String>), Response> {
    if !matches!(q.kind.as_str(), "session" | "digest" | "ask") {
        return Err(error_response(
            StatusCode::BAD_REQUEST,
            "kind must be session, digest or ask",
        ));
    }
    let key = q.key.clone().unwrap_or_default();
    if key.len() > 64 || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(error_response(StatusCode::BAD_REQUEST, "invalid key"));
    }
    let suffix = match (q.kind.as_str(), q.hours) {
        ("digest", Some(h)) if (1..=MAX_HOURS).contains(&h) => Some(format!("-{h}h")),
        ("digest", Some(_)) => {
            return Err(error_response(
                StatusCode::BAD_REQUEST,
                "hours must be 1 to 720",
            ));
        }
        _ => None,
    };
    Ok((key, suffix))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NoteResponse {
    kind: String,
    key: String,
    created_at: String,
    model: String,
    status: String,
    body: serde_json::Value,
}

/// The subject a request names, or the 400 that says why not.
fn subject_of(body: &AskBody, now_secs: i64) -> Result<Subject, &'static str> {
    let hours = body.hours.unwrap_or(DEFAULT_HOURS).clamp(1, MAX_HOURS);
    match body.kind.as_str() {
        "session" => {
            let id = body.recording_id.as_deref().unwrap_or_default();
            Uuid::parse_str(id).map_err(|_| "recordingId must be a recording's id")?;
            Ok(Subject::Session {
                recording_id: id.to_string(),
                chunks: 0,
            })
        }
        "digest" => Ok(Subject::Digest {
            hours,
            window: now_secs - now_secs.rem_euclid(DIGEST_WINDOW_SECS),
        }),
        "ask" => {
            let question = body.question.as_deref().unwrap_or_default().trim();
            if question.is_empty() || question.chars().count() > MAX_QUESTION {
                return Err("question must be 1 to 500 characters");
            }
            Ok(Subject::Ask {
                hours,
                question: question.to_string(),
                ask_id: Uuid::new_v4(),
            })
        }
        _ => Err("kind must be session, digest or ask"),
    }
}

pub async fn ask_insight(
    Path((org_slug, app_slug)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<AskBody>,
) -> Response {
    let outcome = match admin_gate(&headers, &org_slug, &app_slug).await {
        Ok(o) => o,
        Err(r) => return r,
    };
    let environment = match admitted_environment(&outcome, body.environment.clone()).await {
        Ok(e) if e.is_empty() => "production".to_string(),
        Ok(e) => e,
        Err(r) => return r,
    };
    if let Err(r) = insights_or_501() {
        return r;
    }
    let subject = match subject_for(&body, &outcome.app, &environment).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let task = InsightsAiTask::of(&outcome.app, &org_slug, &environment, subject);
    let db = match oxy_platform::db::establish_connection().await {
        Ok(db) => db,
        Err(e) => {
            tracing::error!("insights: db connect failed: {e}");
            return error_response(StatusCode::SERVICE_UNAVAILABLE, "try again");
        }
    };
    match queue_ask(&db, &task, || latest_status(&task)).await {
        Ok(queued) => (
            StatusCode::ACCEPTED,
            Json(serde_json::json!({
                "queued": queued,
                "kind": task.subject.kind(),
                "key": task.subject.key(),
            })),
        )
            .into_response(),
        Err(e) => {
            tracing::warn!(app_id = %outcome.app.id, "insights: queueing failed: {e}");
            error_response(
                StatusCode::SERVICE_UNAVAILABLE,
                "the request could not be queued",
            )
        }
    }
}

/// The subject `body` asks about, with a session's extent filled in, or the
/// 400 or 404 that says why not.
async fn subject_for(
    body: &AskBody,
    app: &entity::apps::Model,
    environment: &str,
) -> Result<Subject, Response> {
    let subject = subject_of(body, chrono::Utc::now().timestamp())
        .map_err(|why| error_response(StatusCode::BAD_REQUEST, why))?;
    with_extent(subject, app, environment).await
}

/// A session subject with how far its recording has reached now
/// (`Subject::Session::chunks`), or a 404 for a recording that is not there.
/// Any other subject as it is.
async fn with_extent(
    subject: Subject,
    app: &entity::apps::Model,
    environment: &str,
) -> Result<Subject, Response> {
    let recording_id = match &subject {
        Subject::Session { recording_id, .. } => recording_id.clone(),
        _ => return Ok(subject),
    };
    let rows = insights_or_501()?
        .list_replays(&ReplayQuery {
            org_id: app.org_id.to_string(),
            app_id: app.id.to_string(),
            environment: environment.to_string(),
            hours: MAX_HOURS,
            limit: 1,
            user_id: String::new(),
            recording_id: recording_id.clone(),
            ..Default::default()
        })
        .await
        .map_err(|e| {
            tracing::warn!(app_id = %app.id, "insights: the recording could not be read: {e}");
            error_response(StatusCode::BAD_GATEWAY, "replay query failed")
        })?;
    let Some(summary) = rows.first() else {
        return Err(error_response(StatusCode::NOT_FOUND, "recording not found"));
    };
    Ok(Subject::Session {
        recording_id,
        chunks: u32::try_from(summary.chunks).unwrap_or(u32::MAX),
    })
}

/// The status of the subject's newest note, if it has one.
async fn latest_status(task: &InsightsAiTask) -> Result<Option<String>, String> {
    let store =
        insights_or_501().map_err(|_| "session insights are not stored here".to_string())?;
    let (org_id, app_id) = (task.org_id.to_string(), task.app_id.to_string());
    let key = task.subject.key();
    let notes = store
        .get_insight_notes(&InsightNoteQuery {
            app: AppKey {
                org_id: &org_id,
                app_id: &app_id,
            },
            environment: &task.environment,
            kind: task.subject.kind(),
            key: &key,
            limit: 1,
            subject_suffix: None,
        })
        .await
        .map_err(|e| e.to_string())?;
    Ok(notes.into_iter().next().map(|note| note.status))
}

pub async fn get_insights(
    Path((org_slug, app_slug)): Path<(String, String)>,
    Query(q): Query<NotesQuery>,
    headers: HeaderMap,
) -> Response {
    let outcome = match admin_gate(&headers, &org_slug, &app_slug).await {
        Ok(o) => o,
        Err(r) => return r,
    };
    let environment = match admitted_environment(&outcome, q.environment.clone()).await {
        Ok(e) => e,
        Err(r) => return r,
    };
    let (key, subject_suffix) = match notes_filter(&q) {
        Ok(f) => f,
        Err(r) => return r,
    };
    let store = match insights_or_501() {
        Ok(s) => s,
        Err(r) => return r,
    };
    let notes = match store
        .get_insight_notes(&InsightNoteQuery {
            app: AppKey {
                org_id: &outcome.app.org_id.to_string(),
                app_id: &outcome.app.id.to_string(),
            },
            environment: &environment,
            kind: &q.kind,
            key: &key,
            limit: q.limit.unwrap_or(10).clamp(1, 50),
            subject_suffix,
        })
        .await
    {
        Ok(n) => n,
        Err(e) => {
            tracing::warn!(app_id = %outcome.app.id, "insights read failed: {e}");
            return error_response(StatusCode::BAD_GATEWAY, "insights query failed");
        }
    };
    let notes: Vec<NoteResponse> = notes
        .into_iter()
        .map(|n| NoteResponse {
            kind: n.kind,
            key: n.subject,
            created_at: n.created_at,
            model: n.model,
            status: n.status,
            body: serde_json::from_str(&n.body).unwrap_or(serde_json::Value::Null),
        })
        .collect();
    Json(serde_json::json!({ "notes": notes })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(kind: &str) -> AskBody {
        AskBody {
            kind: kind.into(),
            recording_id: None,
            hours: None,
            question: None,
            environment: None,
        }
    }

    #[test]
    fn a_digest_asked_twice_in_one_window_names_the_same_window() {
        let a = subject_of(&body("digest"), DIGEST_WINDOW_SECS * 10 + 5).unwrap();
        let b = subject_of(&body("digest"), DIGEST_WINDOW_SECS * 10 + 9_000).unwrap();
        assert_eq!(a, b);
    }

    fn notes(kind: &str, hours: Option<u32>) -> NotesQuery {
        NotesQuery {
            kind: kind.into(),
            key: None,
            environment: None,
            limit: None,
            hours,
        }
    }

    /// The digest panel reads the window it shows: a 24-hour digest keyed
    /// `<window>-24h` is never the answer for 720 hours.
    #[test]
    fn a_digest_read_names_its_window() {
        let suffix = |q: NotesQuery| notes_filter(&q).ok().and_then(|(_, s)| s);
        assert_eq!(suffix(notes("digest", Some(24))).as_deref(), Some("-24h"));
        assert_eq!(suffix(notes("digest", Some(720))).as_deref(), Some("-720h"));
        let digest_24h = Subject::Digest {
            hours: 24,
            window: 1_800_000_000,
        }
        .key();
        assert!(digest_24h.ends_with("-24h") && !digest_24h.ends_with("-720h"));
        assert_eq!(suffix(notes("digest", None)), None, "no window: any digest");
        assert_eq!(
            suffix(notes("session", Some(24))),
            None,
            "only a digest has a window"
        );
        assert!(notes_filter(&notes("digest", Some(0))).is_err());
        assert!(notes_filter(&notes("digest", Some(721))).is_err());
        assert!(notes_filter(&notes("poem", None)).is_err());
    }

    #[test]
    fn a_request_must_name_what_it_asks_about() {
        assert!(subject_of(&body("session"), 0).is_err(), "no recording id");
        assert!(subject_of(&body("ask"), 0).is_err(), "no question");
        assert!(subject_of(&body("poem"), 0).is_err());
        let mut long = body("ask");
        long.question = Some("x".repeat(501));
        assert!(subject_of(&long, 0).is_err());
        let mut ok = body("session");
        ok.recording_id = Some(Uuid::nil().to_string());
        assert!(subject_of(&ok, 0).is_ok());
    }
}
