//! One insights task, end to end: gather the material, ask the model, store
//! the note.
//!
//! **It only informs.** A note is text shown beside sessions; nothing reads it
//! back as a status, a score or an action. A call that fails, or an answer that
//! is not the shape asked for, stores a `failed` note saying so, and the run is
//! still done: the console shows "could not be written" rather than spinning.
//!
//! **It says what it read.** A digest or an answer reads the window's newest
//! [`MAX_SESSIONS`] sessions and up to a week of browser errors; its note
//! carries `coverage` (how many were read, whether the window held more, the
//! oldest read, the hours of errors read), and the model is told the same. A
//! session note carries `extent`: the chunks the recording had when asked and
//! the time its events span, so the console can offer to summarize it again.
//!
//! **A recording deleted meanwhile is not written about.** A privacy delete can
//! run while the model writes. After the answer and before the note is stored,
//! the run checks that what it read is still there: a session note whose chunks
//! are gone is not stored; a digest or an answer that read a deleted session is
//! stored as `failed`, citing nothing. A check that cannot be made counts as a
//! deletion. Each follow-up round of the delete also drops the notes about the
//! recordings it deleted (`replay::forget_task`), for a note stored between
//! this check and the delete.
//!
//! **Nothing is logged** but the class of a failure: no timeline, no question,
//! no answer reaches a log line, and the model call is `private` (no inference
//! span carries its content).

use std::sync::Arc;

use async_trait::async_trait;
use oxy_observability::{
    AppKey, ClientErrorGroup, InsightNoteRecord, ObservabilityStore, ReplayChunkRef, ReplayQuery,
    ReplaySummary, SessionInsightsStore,
};
use serde_json::{Value, json};

use super::inputs::{clip, session_line, timeline};
use super::prompts;
use super::task::{InsightsAiTask, Subject};

/// Sessions a digest or an answer is drawn from: the window's newest. One more
/// is read, to know whether the window held more than were read.
const MAX_SESSIONS: u32 = 200;
const MAX_ERROR_GROUPS: u32 = 15;
/// Browser errors are read over the window, up to a week.
const MAX_ERROR_HOURS: u32 = 24 * 7;
/// The check after the answer reads this many of the window's newest sessions:
/// the ones the run read, and room for those active since.
const RECHECK_SESSIONS: u32 = MAX_SESSIONS * 5;

/// The model, behind a trait so a run is testable without one.
#[async_trait]
pub trait InsightModel: Send + Sync {
    fn name(&self) -> &str;
    async fn ask(&self, system: &str, text: &str) -> Result<String, &'static str>;
}

/// Run one task. `Ok` carries a one-line account for the run's answer; `Err`
/// only when nothing could be stored at all.
pub async fn run(
    store: &Arc<dyn ObservabilityStore>,
    task: &InsightsAiTask,
    model: Result<&dyn InsightModel, String>,
) -> Result<String, String> {
    let insights = store
        .session_insights()
        .ok_or("observability capture is not configured")?;
    let material = gather(store, insights, task).await?;
    let (status, mut body, model_name) = match model {
        Err(why) => ("skipped", json!({ "reason": why }), String::new()),
        Ok(model) => {
            let (status, body) = ask(model, task, &material).await;
            (status, body, model.name().to_string())
        }
    };
    if deleted_since_read(insights, task, &material).await {
        return match deleted_note(&task.subject) {
            None => Ok("session note not stored: the recording was deleted".to_string()),
            Some(body) => store_note(insights, task, "failed", body, String::new()).await,
        };
    }
    stamp(&mut body, &material.reach);
    store_note(insights, task, status, body, model_name).await
}

/// Put what was read beside the answer: `coverage` or `extent`.
fn stamp(body: &mut Value, reach: &Reach) {
    let (key, reach) = reach.json();
    if let Some(fields) = body.as_object_mut() {
        fields.insert(key.to_string(), reach);
    }
}

async fn store_note(
    insights: &dyn SessionInsightsStore,
    task: &InsightsAiTask,
    status: &str,
    body: Value,
    model: String,
) -> Result<String, String> {
    insights
        .insert_insight_note(InsightNoteRecord {
            timestamp_ms: chrono::Utc::now().timestamp_millis(),
            org_id: task.org_id.to_string(),
            app_id: task.app_id.to_string(),
            environment: task.environment.clone(),
            kind: task.subject.kind().to_string(),
            subject: task.subject.key(),
            model,
            status: status.to_string(),
            body: body.to_string(),
        })
        .await
        .map_err(|e| format!("the note could not be stored: {e}"))?;
    Ok(format!("{} note {status}", task.subject.kind()))
}

/// What the model reads, and the recording ids it may cite.
pub struct Material {
    pub lines: Vec<String>,
    pub known: Vec<String>,
    /// What was read, stored with the note and checked again after the answer.
    pub reach: Reach,
    /// When the material had been read (Unix ms, the server's clock, as the
    /// index stamps chunks).
    pub read_at_ms: i64,
}

/// What one run read.
#[derive(Debug, Clone, PartialEq)]
pub enum Reach {
    /// A window's newest sessions.
    Window {
        sessions_read: usize,
        /// The window held more than were read.
        capped: bool,
        /// When the oldest session read began (Unix ms).
        oldest_ms: Option<i64>,
        /// The hours of browser errors read; 0 when none were.
        errors_hours: u32,
    },
    /// One recording, as far as it had reached.
    Session {
        /// Its chunks when asked, as the session list counts them.
        chunks: u32,
        /// First event to last of what was read.
        duration_ms: i64,
        /// The chunks read, by object key.
        keys: Vec<String>,
    },
}

impl Reach {
    /// The note body's field for it: `coverage` or `extent`.
    fn json(&self) -> (&'static str, Value) {
        match self {
            Reach::Window {
                sessions_read,
                capped,
                oldest_ms,
                errors_hours,
            } => (
                "coverage",
                json!({
                    "sessionsRead": sessions_read,
                    "capped": capped,
                    "oldestMs": oldest_ms,
                    "errorsHours": errors_hours,
                }),
            ),
            Reach::Session {
                chunks,
                duration_ms,
                ..
            } => (
                "extent",
                json!({ "chunks": chunks, "durationMs": duration_ms }),
            ),
        }
    }
}

async fn gather(
    store: &Arc<dyn ObservabilityStore>,
    insights: &dyn SessionInsightsStore,
    task: &InsightsAiTask,
) -> Result<Material, String> {
    match &task.subject {
        Subject::Session {
            recording_id,
            chunks,
        } => session_material(insights, task, recording_id, *chunks).await,
        Subject::Digest { hours, .. } | Subject::Ask { hours, .. } => {
            window_material(store, insights, task, *hours).await
        }
    }
}

async fn session_material(
    insights: &dyn SessionInsightsStore,
    task: &InsightsAiTask,
    recording_id: &str,
    chunks: u32,
) -> Result<Material, String> {
    let refs = chunks_of(insights, task, recording_id)
        .await
        .map_err(|e| format!("the recording could not be read: {e}"))?;
    let read_at_ms = chrono::Utc::now().timestamp_millis();
    let keys: Vec<String> = refs.into_iter().map(|c| c.object_key).collect();
    let key_refs: Vec<&str> = keys.iter().map(String::as_str).collect();
    let events = crate::replay::playback::events_for_keys(&key_refs).await;
    let reach = Reach::Session {
        // A task queued before tasks carried the count: what was read.
        chunks: if chunks > 0 {
            chunks
        } else {
            keys.len() as u32
        },
        duration_ms: span_of(&events),
        keys,
    };
    Ok(Material {
        lines: timeline(&events, &task.base_path, &task.app_slug),
        known: vec![recording_id.to_string()],
        reach,
        read_at_ms,
    })
}

async fn chunks_of(
    insights: &dyn SessionInsightsStore,
    task: &InsightsAiTask,
    recording_id: &str,
) -> Result<Vec<ReplayChunkRef>, oxy_shared::errors::OxyError> {
    let (org, app) = (task.org_id.to_string(), task.app_id.to_string());
    let key = AppKey {
        org_id: &org,
        app_id: &app,
    };
    insights.get_replay_chunks(key, recording_id, None).await
}

/// First event to last, in ms (0 with fewer than two timed events).
fn span_of(events: &[Value]) -> i64 {
    let times = events
        .iter()
        .filter_map(|e| e.get("timestamp").and_then(Value::as_i64))
        .filter(|ts| *ts > 0);
    let (first, last) = times.fold((i64::MAX, i64::MIN), |(lo, hi), t| (lo.min(t), hi.max(t)));
    if first <= last { last - first } else { 0 }
}

fn window_query(task: &InsightsAiTask, hours: u32, limit: u32) -> ReplayQuery {
    ReplayQuery {
        org_id: task.org_id.to_string(),
        app_id: task.app_id.to_string(),
        environment: task.environment.clone(),
        hours,
        limit,
        ..Default::default()
    }
}

async fn window_material(
    store: &Arc<dyn ObservabilityStore>,
    insights: &dyn SessionInsightsStore,
    task: &InsightsAiTask,
    hours: u32,
) -> Result<Material, String> {
    let mut sessions = insights
        .list_replays(&window_query(task, hours, MAX_SESSIONS + 1))
        .await
        .map_err(|e| format!("the sessions could not be read: {e}"))?;
    let read_at_ms = chrono::Utc::now().timestamp_millis();
    let capped = sessions.len() > MAX_SESSIONS as usize;
    sessions.truncate(MAX_SESSIONS as usize);
    let (errors, errors_hours) = errors_of(store, task, hours).await;
    let reach = Reach::Window {
        sessions_read: sessions.len(),
        capped,
        oldest_ms: sessions.iter().filter_map(|s| ms_of(&s.started_at)).min(),
        errors_hours,
    };
    let mut lines = vec![sessions_heading(sessions.len(), hours, capped)];
    lines.extend(sessions.iter().map(session_line));
    lines.extend(error_lines(&errors, errors_hours));
    Ok(Material {
        lines,
        known: sessions.into_iter().map(|s| s.recording_id).collect(),
        reach,
        read_at_ms,
    })
}

/// The window's browser errors, and the hours they were read over: production
/// only (`custom_app_client_errors` keeps no other environment's, so another
/// environment's digest goes without rather than borrowing production's and
/// blaming its sessions for them), up to a week. 0 hours when none were read.
async fn errors_of(
    store: &Arc<dyn ObservabilityStore>,
    task: &InsightsAiTask,
    hours: u32,
) -> (Vec<ClientErrorGroup>, u32) {
    if !is_production(&task.environment) {
        return (Vec::new(), 0);
    }
    let (org, app) = (task.org_id.to_string(), task.app_id.to_string());
    let span = hours.min(MAX_ERROR_HOURS);
    match store
        .get_client_errors(&org, &app, span, MAX_ERROR_GROUPS, "")
        .await
    {
        Ok(errors) => (errors, span),
        Err(e) => {
            tracing::warn!(app_id = %task.app_id, "session insights: browser errors not read: {e}");
            (Vec::new(), 0)
        }
    }
}

/// The material's first line: what was read, and whether it was all.
fn sessions_heading(read: usize, hours: u32, capped: bool) -> String {
    if capped {
        format!(
            "The newest {read} sessions of the last {hours} hours (the window held more; older \
             sessions were not read):"
        )
    } else {
        format!("{read} sessions in the last {hours} hours:")
    }
}

/// The browser errors as the model reads them, with the span they cover.
fn error_lines(errors: &[ClientErrorGroup], errors_hours: u32) -> Vec<String> {
    if errors_hours == 0 {
        return vec!["Browser errors were not read for this window.".to_string()];
    }
    if errors.is_empty() {
        return vec![format!(
            "No browser errors in the last {errors_hours} hours."
        )];
    }
    let mut lines = vec![format!("Browser errors in the last {errors_hours} hours:")];
    lines.extend(errors.iter().map(|e| {
        format!(
            "{}: {} ({} times in {} sessions, on {})",
            clip(&e.error_name),
            clip(&e.message),
            e.occurrences,
            e.sessions,
            clip(&e.path)
        )
    }));
    lines
}

/// A list row's `started_at` (`2026-12-16T08:00:00.123Z`) in Unix ms.
fn ms_of(started_at: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(started_at)
        .map(|t| t.timestamp_millis())
        .ok()
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(started_at, "%Y-%m-%d %H:%M:%S%.f")
                .ok()
                .map(|t| t.and_utc().timestamp_millis())
        })
}

fn is_production(environment: &str) -> bool {
    environment.is_empty() || environment == "production"
}

/// Whether a recording the material was read from has been deleted since it
/// was read. A check that cannot be made counts as a deletion.
async fn deleted_since_read(
    insights: &dyn SessionInsightsStore,
    task: &InsightsAiTask,
    m: &Material,
) -> bool {
    let checked = match (&m.reach, &task.subject) {
        (Reach::Session { keys, .. }, Subject::Session { recording_id, .. }) => {
            chunks_of(insights, task, recording_id)
                .await
                .map(|now| keys_gone(keys, &now))
        }
        (Reach::Window { .. }, Subject::Digest { hours, .. } | Subject::Ask { hours, .. }) => {
            // An hour wider: the window moved on while the model wrote.
            let query = window_query(task, hours.saturating_add(1), RECHECK_SESSIONS);
            insights
                .list_replays(&query)
                .await
                .map(|now| sessions_gone(&m.known, &now, m.read_at_ms))
        }
        _ => Ok(false),
    };
    checked.unwrap_or_else(|e| {
        tracing::warn!(app_id = %task.app_id, "session insights: deletions not checked: {e}");
        true
    })
}

/// A chunk read is no longer there.
fn keys_gone(read: &[String], now: &[ReplayChunkRef]) -> bool {
    read.iter().any(|k| !now.iter().any(|c| &c.object_key == k))
}

/// A session read is no longer listed, or what is listed under its id all
/// arrived after the read (a tab still open after the delete went on
/// recording under the same id).
fn sessions_gone(read: &[String], now: &[ReplaySummary], read_at_ms: i64) -> bool {
    read.iter()
        .any(|id| match now.iter().find(|s| &s.recording_id == id) {
            None => true,
            Some(s) => ms_of(&s.started_at).is_some_and(|t| t > read_at_ms),
        })
}

/// The note stored in place of one about a deleted recording: none for a
/// session, a `failed` one citing nothing for a digest or an answer.
fn deleted_note(subject: &Subject) -> Option<Value> {
    match subject {
        Subject::Session { .. } => None,
        Subject::Digest { .. } => Some(json!({
            "reason": "a session it read was deleted while it was being written; write it again"
        })),
        Subject::Ask { .. } => Some(json!({
            "reason": "a recording was deleted during this answer; ask again"
        })),
    }
}

async fn ask(
    model: &dyn InsightModel,
    task: &InsightsAiTask,
    m: &Material,
) -> (&'static str, Value) {
    let (system, question) = match &task.subject {
        Subject::Session { .. } => (prompts::session_system(), None),
        Subject::Digest { .. } => (prompts::digest_system(), None),
        Subject::Ask { question, .. } => (prompts::ask_system(), Some(question.as_str())),
    };
    if m.lines.is_empty()
        || (m.known.is_empty() && !matches!(task.subject, Subject::Session { .. }))
    {
        return ("done", empty_answer(&task.subject));
    }
    let answer = match model
        .ask(&system, &prompts::material(&m.lines, question))
        .await
    {
        Ok(a) => a,
        Err(class) => {
            tracing::warn!(app_id = %task.app_id, class, "session insights: the model call failed");
            return (
                "failed",
                json!({ "reason": format!("the call to the model failed ({class})") }),
            );
        }
    };
    let read = match &task.subject {
        Subject::Session { .. } => prompts::read_session(&answer),
        Subject::Digest { .. } => prompts::read_digest(&answer, &m.known),
        Subject::Ask { .. } => prompts::read_ask(&answer, &m.known),
    };
    match read {
        Some(body) => ("done", body),
        None => (
            "failed",
            json!({ "reason": "the model's answer was not in the shape asked for" }),
        ),
    }
}

/// What a window with nothing in it reads as, without paying for a call.
fn empty_answer(subject: &Subject) -> Value {
    match subject {
        Subject::Session { .. } => {
            json!({ "summary": "This recording has no moments to describe.", "notes": [] })
        }
        Subject::Digest { .. } => {
            json!({ "headline": "No sessions were recorded in this window.", "findings": [] })
        }
        Subject::Ask { .. } => {
            json!({ "answer": "No sessions were recorded in this window, so there is nothing to answer from.", "sessions": [] })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const READ_AT: i64 = 1_800_000_000_000;

    fn listed(id: &str, started_at: &str) -> ReplaySummary {
        ReplaySummary {
            recording_id: id.into(),
            started_at: started_at.into(),
            ..Default::default()
        }
    }

    /// A digest of 30 days on a busy app read the newest 200 sessions and a
    /// week of errors; its note says so, as does what the model was told.
    #[test]
    fn a_window_note_says_what_it_read() {
        let reach = Reach::Window {
            sessions_read: 200,
            capped: true,
            oldest_ms: Some(READ_AT - 3_600_000),
            errors_hours: 168,
        };
        let mut body = json!({ "headline": "Uploads fail.", "findings": [] });
        stamp(&mut body, &reach);
        assert_eq!(
            body["coverage"],
            json!({ "sessionsRead": 200, "capped": true, "oldestMs": READ_AT - 3_600_000, "errorsHours": 168 })
        );
        assert!(
            sessions_heading(200, 720, true)
                .starts_with("The newest 200 sessions of the last 720 hours")
        );
        assert_eq!(
            sessions_heading(3, 24, false),
            "3 sessions in the last 24 hours:"
        );
        assert_eq!(
            error_lines(&[], 0),
            ["Browser errors were not read for this window."]
        );
        assert_eq!(
            error_lines(&[], 24),
            ["No browser errors in the last 24 hours."]
        );
        let none = Reach::Window {
            sessions_read: 0,
            capped: false,
            oldest_ms: None,
            errors_hours: 0,
        };
        assert_eq!(none.json().1["oldestMs"], Value::Null);
    }

    /// A session note says how far the recording had got: the chunks as the
    /// list counts them, and the time its events span.
    #[test]
    fn a_session_note_says_how_far_it_read() {
        let events = vec![
            json!({ "type": 4, "timestamp": 1_000 }),
            json!({ "type": 3, "timestamp": 0 }),
            json!({ "type": 3, "timestamp": 62_000 }),
        ];
        assert_eq!(span_of(&events), 61_000);
        assert_eq!(span_of(&events[..1]), 0);
        let reach = Reach::Session {
            chunks: 12,
            duration_ms: 61_000,
            keys: vec![],
        };
        let mut body = json!({ "summary": "Filled the checklist.", "notes": [] });
        stamp(&mut body, &reach);
        assert_eq!(
            body["extent"],
            json!({ "chunks": 12, "durationMs": 61_000 })
        );
    }

    /// A delete ran while the model wrote: a session it read is gone, or what
    /// is listed under its id arrived after the read.
    #[test]
    fn a_session_deleted_while_the_model_wrote_is_noticed() {
        let read = vec!["r1".to_string(), "r2".to_string()];
        let before = "2027-01-15T08:00:00.000Z";
        let after = "2027-01-15T08:30:00.000Z";
        let at = ms_of("2027-01-15T08:10:00Z").unwrap();
        let kept = [
            listed("r2", before),
            listed("r1", before),
            listed("r3", after),
        ];
        assert!(
            !sessions_gone(&read, &kept, at),
            "a new session is not a deletion"
        );
        assert!(sessions_gone(&read, &[listed("r1", before)], at));
        assert!(sessions_gone(
            &read,
            &[listed("r1", before), listed("r2", after)],
            at
        ));
        let chunk = |k: &str| ReplayChunkRef {
            seq: 0,
            object_key: k.into(),
            landed_ms: 0,
        };
        let keys = vec!["a/00000.json.gz".to_string(), "a/00001.json.gz".to_string()];
        let grown = [
            chunk("a/00000.json.gz"),
            chunk("a/00001.json.gz"),
            chunk("a/00002.json.gz"),
        ];
        assert!(
            !keys_gone(&keys, &grown),
            "a recording that grew still has what was read"
        );
        assert!(keys_gone(&keys, &grown[2..]));
    }

    #[test]
    fn a_deleted_recording_leaves_no_session_note_and_a_failed_window_one() {
        assert!(
            deleted_note(&Subject::Session {
                recording_id: "r1".into(),
                chunks: 3
            })
            .is_none()
        );
        let digest = deleted_note(&Subject::Digest {
            hours: 24,
            window: 0,
        })
        .unwrap();
        assert!(digest["reason"].as_str().unwrap().contains("deleted"));
        assert!(digest.get("findings").is_none(), "it cites nothing");
        let ask = deleted_note(&Subject::Ask {
            hours: 24,
            question: "why".into(),
            ask_id: uuid::Uuid::nil(),
        })
        .unwrap();
        assert_eq!(
            ask["reason"],
            "a recording was deleted during this answer; ask again"
        );
    }

    #[test]
    fn a_start_time_reads_in_either_spelling() {
        assert_eq!(ms_of("2027-01-15T08:00:00.250Z"), Some(1_800_000_000_250));
        assert_eq!(ms_of("2027-01-15 08:00:00"), Some(1_800_000_000_000));
        assert_eq!(ms_of(""), None);
    }

    #[test]
    fn an_empty_window_answers_without_a_model() {
        assert_eq!(
            empty_answer(&Subject::Digest {
                hours: 24,
                window: 0
            })["findings"],
            json!([])
        );
    }
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod run_tests;
