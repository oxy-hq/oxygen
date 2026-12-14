//! One insights task, end to end: gather the material, ask the model, store
//! the note.
//!
//! **It only informs.** A note is text shown beside sessions; nothing reads it
//! back as a status, a score or an action. A call that fails, or an answer that
//! is not the shape asked for, stores a `failed` note saying so, and the run is
//! still done: the console shows "could not be written" rather than spinning.
//!
//! **Nothing is logged** but the class of a failure: no timeline, no question,
//! no answer reaches a log line, and the model call is `private` (no inference
//! span carries its content).

use std::sync::Arc;

use async_trait::async_trait;
use oxy_observability::{
    AppKey, InsightNoteRecord, ObservabilityStore, ReplayQuery, ReplaySummary, SessionInsightsStore,
};
use serde_json::{Value, json};

use super::inputs::{clip, timeline};
use super::prompts;
use super::task::{InsightsAiTask, Subject};

/// Sessions a digest or an answer is drawn from: the window's newest.
const MAX_SESSIONS: u32 = 200;
const MAX_ERROR_GROUPS: u32 = 15;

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
    let (status, body, model_name) = match model {
        Err(why) => ("skipped", json!({ "reason": why }), String::new()),
        Ok(model) => {
            let (status, body) = ask(model, task, &material).await;
            (status, body, model.name().to_string())
        }
    };
    insights
        .insert_insight_note(InsightNoteRecord {
            timestamp_ms: chrono::Utc::now().timestamp_millis(),
            org_id: task.org_id.to_string(),
            app_id: task.app_id.to_string(),
            environment: task.environment.clone(),
            kind: task.subject.kind().to_string(),
            subject: task.subject.key(),
            model: model_name,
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
}

async fn gather(
    store: &Arc<dyn ObservabilityStore>,
    insights: &dyn SessionInsightsStore,
    task: &InsightsAiTask,
) -> Result<Material, String> {
    let (org, app) = (task.org_id.to_string(), task.app_id.to_string());
    match &task.subject {
        Subject::Session { recording_id, .. } => {
            let chunks = insights
                .get_replay_chunks(
                    AppKey {
                        org_id: &org,
                        app_id: &app,
                    },
                    recording_id,
                    None,
                )
                .await
                .map_err(|e| format!("the recording could not be read: {e}"))?;
            let keys: Vec<&str> = chunks.iter().map(|c| c.object_key.as_str()).collect();
            let events = crate::replay::playback::events_for_keys(&keys).await;
            Ok(Material {
                lines: timeline(&events, &task.base_path),
                known: vec![recording_id.clone()],
            })
        }
        Subject::Digest { hours, .. } | Subject::Ask { hours, .. } => {
            window_material(store, insights, task, *hours).await
        }
    }
}

async fn window_material(
    store: &Arc<dyn ObservabilityStore>,
    insights: &dyn SessionInsightsStore,
    task: &InsightsAiTask,
    hours: u32,
) -> Result<Material, String> {
    let (org, app) = (task.org_id.to_string(), task.app_id.to_string());
    let sessions = insights
        .list_replays(&ReplayQuery {
            org_id: org.clone(),
            app_id: app.clone(),
            environment: task.environment.clone(),
            hours,
            limit: MAX_SESSIONS,
            user_id: String::new(),
            recording_id: String::new(),
            ..Default::default()
        })
        .await
        .map_err(|e| format!("the sessions could not be read: {e}"))?;
    // Browser errors are kept for production only (`custom_app_client_errors`),
    // so another environment's digest goes without rather than borrowing
    // production's and blaming its sessions for them.
    let errors = if is_production(&task.environment) {
        store
            .get_client_errors(&org, &app, hours.min(24 * 7), MAX_ERROR_GROUPS, "")
            .await
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut lines = vec![format!(
        "{} sessions in the last {hours} hours:",
        sessions.len()
    )];
    lines.extend(sessions.iter().map(session_line));
    if !errors.is_empty() {
        lines.push("Browser errors in the same window:".to_string());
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
    }
    Ok(Material {
        lines,
        known: sessions.into_iter().map(|s| s.recording_id).collect(),
    })
}

fn is_production(environment: &str) -> bool {
    environment.is_empty() || environment == "production"
}

/// One session as one line of a digest's material.
pub fn session_line(s: &ReplaySummary) -> String {
    let screens: Vec<String> = s.paths.iter().take(8).map(|p| clip(p)).collect();
    format!(
        "{} | {} | {} | screens {} | clicks {} | rage {} | dead {} | errors {} | failed requests {}",
        s.recording_id,
        super::inputs::clock(s.duration_ms as i64),
        device(s.viewport_width),
        if screens.is_empty() {
            "-".to_string()
        } else {
            screens.join(" > ")
        },
        s.clicks,
        s.rage_clicks,
        s.dead_clicks,
        s.errors,
        s.network_errors,
    )
}

fn device(width: u32) -> &'static str {
    match width {
        0 => "unknown device",
        w if w < 600 => "phone",
        w if w < 1200 => "tablet",
        _ => "desk",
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

    #[test]
    fn a_session_line_carries_its_id_and_its_trouble() {
        let s = ReplaySummary {
            recording_id: "r1".into(),
            duration_ms: 125_000,
            viewport_width: 800,
            paths: vec!["/a".into(), "/b<script>".into()],
            rage_clicks: 2,
            errors: 1,
            ..Default::default()
        };
        let line = session_line(&s);
        assert!(
            line.starts_with("r1 | 2:05 | tablet | screens /a > /b‹script› |"),
            "{line}"
        );
        assert!(line.contains("rage 2 | dead 0 | errors 1"));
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
