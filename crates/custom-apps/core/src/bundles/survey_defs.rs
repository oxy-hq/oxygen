//! `insights.surveys` in `oxy-app.json`: the in-app surveys an app declares.
//!
//! ```json
//! "insights": { "surveys": [{
//!   "id": "checklist-ease",
//!   "trigger": { "screen": "/checklists", "delaySeconds": 5 },
//!   "questions": [
//!     { "id": "ease", "type": "stars", "prompt": "How easy was today's checklist?" },
//!     { "id": "why", "type": "text", "prompt": "What made it hard?",
//!       "showIf": { "question": "ease", "atMost": 3 } }
//!   ] }] }
//! ```
//!
//! Question types: `nps` (0–10), `stars` (1–5), `thumbs` (1 / 0), `choice`
//! (2–8 `options`) and `text` (up to 1,000 characters). A survey shows on its
//! `trigger.screen` (a path prefix) after `delaySeconds`, or when the app calls
//! `window.oxySurvey.show(id)`; once per person unless `once` is false, and on a
//! `sample` share of visits.
//!
//! `"menu": true` offers a survey from the SDK shell's rail and phone menu, as
//! "Send feedback" (or its `title`), for the person to open whenever they want
//! to say something. Opened that way it shows every time (`once` and `sample`
//! govern only its trigger). One survey per app: a second `menu` is ignored.
//!
//! Validated here at publish. A survey that breaks a rule is **dropped**, with
//! the reason logged, never a failed publish: an optional feedback widget is not
//! a reason to stop a release.

use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_SURVEYS: usize = 10;
const MAX_QUESTIONS: usize = 8;
const MAX_PROMPT: usize = 200;
const MAX_OPTIONS: usize = 8;
const MAX_OPTION: usize = 60;
const MAX_ID: usize = 64;
const MAX_DELAY_SECONDS: u64 = 3_600;
const QUESTION_TYPES: [&str; 5] = ["nps", "stars", "thumbs", "choice", "text"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurveyDef {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thanks: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<SurveyTrigger>,
    /// Once per person (remembered in their browser). Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub once: Option<bool>,
    /// Share of visits shown the survey, 0–1. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample: Option<serde_json::Number>,
    /// Offered from the app shell's menu ("Send feedback"). Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu: Option<bool>,
    pub questions: Vec<SurveyQuestion>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurveyTrigger {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_seconds: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurveyQuestion {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_if: Option<ShowIf>,
}

/// Ask this question only when an earlier scale answer is within bounds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShowIf {
    pub question: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_most: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_least: Option<i64>,
}

fn is_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_ID
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Why a survey is not usable, or `None` when it is.
fn problem(s: &SurveyDef) -> Option<String> {
    if !is_id(&s.id) {
        return Some("its id must be letters, digits, - or _ (up to 64)".into());
    }
    if s.questions.is_empty() || s.questions.len() > MAX_QUESTIONS {
        return Some(format!("it needs 1 to {MAX_QUESTIONS} questions"));
    }
    if s.sample
        .as_ref()
        .is_some_and(|p| !p.as_f64().is_some_and(|p| (0.0..=1.0).contains(&p)))
    {
        return Some("sample must be between 0 and 1".into());
    }
    if let Some(why) = s.trigger.as_ref().and_then(trigger_problem) {
        return Some(why);
    }
    let mut seen: Vec<&str> = Vec::new();
    for q in &s.questions {
        if let Some(why) = question_problem(q, &seen) {
            return Some(why);
        }
        seen.push(&q.id);
    }
    None
}

fn trigger_problem(t: &SurveyTrigger) -> Option<String> {
    if t.screen
        .as_deref()
        .is_some_and(|p| !p.starts_with('/') || p.len() > 256)
    {
        return Some("trigger.screen must be a path such as /checklists".into());
    }
    if t.delay_seconds.is_some_and(|d| d > MAX_DELAY_SECONDS) {
        return Some("trigger.delaySeconds is at most 3600".into());
    }
    None
}

/// Why one question is not usable; `before` are the ids asked ahead of it.
fn question_problem(q: &SurveyQuestion, before: &[&str]) -> Option<String> {
    if !is_id(&q.id) || before.contains(&q.id.as_str()) {
        return Some(format!("question id {:?} is invalid or repeated", q.id));
    }
    if !QUESTION_TYPES.contains(&q.kind.as_str()) {
        return Some(format!(
            "question {} has an unknown type {:?}",
            q.id, q.kind
        ));
    }
    if q.prompt.trim().is_empty() || q.prompt.chars().count() > MAX_PROMPT {
        return Some(format!(
            "question {} needs a prompt of 1 to {MAX_PROMPT} characters",
            q.id
        ));
    }
    if q.kind == "choice" && !choices_ok(&q.options) {
        return Some(format!(
            "choice question {} needs 2 to {MAX_OPTIONS} short options",
            q.id
        ));
    }
    match &q.show_if {
        Some(rule) if !before.contains(&rule.question.as_str()) => Some(format!(
            "question {} shows after {:?}, which does not come before it",
            q.id, rule.question
        )),
        _ => None,
    }
}

fn choices_ok(options: &[String]) -> bool {
    (2..=MAX_OPTIONS).contains(&options.len())
        && options
            .iter()
            .all(|o| !o.trim().is_empty() && o.chars().count() <= MAX_OPTION)
}

/// The usable surveys in `insights.surveys`, in order, at most ten, each id
/// once, at most one in the menu. Every dropped one is logged with why.
pub fn surveys_of(value: Option<&Value>) -> Vec<SurveyDef> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    let mut out: Vec<SurveyDef> = Vec::new();
    for item in items {
        let mut survey: SurveyDef = match serde_json::from_value(item.clone()) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("insights.surveys: a survey was dropped: {e}");
                continue;
            }
        };
        if let Some(why) = problem(&survey) {
            tracing::warn!(survey = %survey.id, "insights.surveys: dropped because {why}");
            continue;
        }
        if out.iter().any(|s| s.id == survey.id) || out.len() >= MAX_SURVEYS {
            tracing::warn!(survey = %survey.id, "insights.surveys: dropped (repeated id or past ten)");
            continue;
        }
        if survey.menu == Some(true) && out.iter().any(|s| s.menu == Some(true)) {
            tracing::warn!(survey = %survey.id, "insights.surveys: kept out of the menu (another survey is in it)");
            survey.menu = None;
        }
        out.push(survey);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn survey(questions: Value) -> Value {
        json!({ "id": "s1", "trigger": { "screen": "/checklists", "delaySeconds": 5 }, "questions": questions })
    }

    #[test]
    fn a_good_survey_round_trips_in_the_pages_spelling() {
        let v = json!([survey(json!([
            { "id": "ease", "type": "stars", "prompt": "How easy?" },
            { "id": "why", "type": "text", "prompt": "What made it hard?", "showIf": { "question": "ease", "atMost": 3 } }
        ]))]);
        let parsed = surveys_of(Some(&v));
        assert_eq!(parsed.len(), 1);
        let back = serde_json::to_value(&parsed[0]).unwrap();
        assert_eq!(back["trigger"]["delaySeconds"], 5);
        assert_eq!(back["questions"][1]["showIf"]["atMost"], 3);
        assert_eq!(back["questions"][0]["type"], "stars");
    }

    #[test]
    fn one_survey_is_in_the_menu_and_a_second_keeps_its_place_without_it() {
        let q = json!([{ "id": "q", "type": "text", "prompt": "Tell us more" }]);
        let v = json!([
            { "id": "feedback", "menu": true, "once": false, "questions": q },
            { "id": "also", "menu": true, "questions": q },
            { "id": "plain", "questions": q },
        ]);
        let parsed = surveys_of(Some(&v));
        let menus: Vec<(&str, Option<bool>)> =
            parsed.iter().map(|s| (s.id.as_str(), s.menu)).collect();
        assert_eq!(
            menus,
            [("feedback", Some(true)), ("also", None), ("plain", None)]
        );
        let back = serde_json::to_value(&parsed[0]).unwrap();
        assert_eq!(back["menu"], true);
        assert!(
            serde_json::to_value(&parsed[2])
                .unwrap()
                .get("menu")
                .is_none()
        );
    }

    #[test]
    fn a_broken_survey_is_dropped_not_fatal() {
        let v = json!([
            survey(json!([{ "id": "q", "type": "poll", "prompt": "?" }])),
            survey(
                json!([{ "id": "q", "type": "choice", "prompt": "Pick", "options": ["only one"] }])
            ),
            survey(
                json!([{ "id": "q", "type": "text", "prompt": "x", "showIf": { "question": "later" } }])
            ),
            json!({ "id": "bad id!", "questions": [{ "id": "q", "type": "nps", "prompt": "?" }] }),
            json!("not an object"),
            json!({ "id": "ok", "questions": [{ "id": "q", "type": "nps", "prompt": "Recommend us?" }] }),
        ]);
        let parsed = surveys_of(Some(&v));
        assert_eq!(
            parsed.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            vec!["ok"]
        );
    }

    #[test]
    fn a_repeated_id_keeps_the_first() {
        let one = json!({ "id": "dup", "questions": [{ "id": "q", "type": "thumbs", "prompt": "Good?" }] });
        assert_eq!(surveys_of(Some(&json!([one.clone(), one]))).len(), 1);
    }
}
