//! What the app and its forms said about a session, read from one chunk's
//! custom events at ingest: `oxy-tags` (the app's own `window.oxyReplay.tag`),
//! `oxy-field` (a form field focused, then left) and `oxy-form` (a form
//! submitted, or the app said one was done: `window.oxyReplay.formDone`, sent
//! with `done: 1`). The recorder sends no value of any field, only whether it
//! held something. A visit a hidden page interrupted is sent in segments; each
//! segment after the first carries `cont: 1`, so it adds to its visit rather
//! than counting as another.
//!
//! Pure, like [`super::summary`]. Everything is bounded here, since the app's
//! own JavaScript can post a chunk too.

use serde_json::Value;

use super::screens::Screens;
use oxy_observability::{ReplayField, ReplaySubmit};

/// Tags per chunk, and their size. A tag is for narrowing a list: a store, a
/// role, a kiosk, a step reached.
pub const MAX_TAGS: usize = 20;
pub const MAX_TAG_KEY: usize = 40;
pub const MAX_TAG_VALUE: usize = 100;
/// Field visits and submits per chunk: five seconds of typing.
const MAX_FIELDS: usize = 200;
const MAX_SUBMITS: usize = 50;
const MAX_NAME: usize = 80;
/// An hour in one field is a tab left open, not time spent.
const MAX_FIELD_MS: u64 = 3_600_000;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Marks {
    /// `key=value`, each once.
    pub tags: Vec<String>,
    pub fields: Vec<ReplayField>,
    pub submits: Vec<ReplaySubmit>,
}

/// A tag key: letters, digits and `_ . : -`, so `key=value` splits at its
/// first `=`.
pub fn is_tag_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_TAG_KEY
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-'))
}

/// A tag's value as text: a string, number or boolean, trimmed and bounded;
/// anything else is no value.
fn tag_value(value: &Value) -> Option<String> {
    let text = match value {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return None,
    };
    (!text.is_empty()).then(|| text.chars().take(MAX_TAG_VALUE).collect())
}

fn name(p: Option<&Value>, key: &str) -> String {
    p.and_then(|p| p.get(key))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .chars()
        .take(MAX_NAME)
        .collect()
}

/// A yes/no the recorder sends as `1` (or `true`); anything else is no.
fn flag(p: Option<&Value>, key: &str) -> bool {
    p.and_then(|p| p.get(key))
        .is_some_and(|v| v.as_u64() == Some(1) || v.as_bool() == Some(true))
}

fn custom_payload<'a>(event: &'a Value) -> Option<(&'a str, Option<&'a Value>)> {
    let data = event.get("data")?;
    if event.get("type").and_then(Value::as_u64) != Some(5) {
        return None;
    }
    Some((data.get("tag")?.as_str()?, data.get("payload")))
}

fn add_tags(out: &mut Marks, payload: Option<&Value>) {
    let Some(tags) = payload
        .and_then(|p| p.get("tags"))
        .and_then(Value::as_object)
    else {
        return;
    };
    for (key, value) in tags {
        let Some(value) = tag_value(value).filter(|_| is_tag_key(key)) else {
            continue;
        };
        let tag = format!("{key}={value}");
        if out.tags.len() < MAX_TAGS && !out.tags.contains(&tag) {
            out.tags.push(tag);
        }
    }
}

fn add_field(out: &mut Marks, payload: Option<&Value>, at: i64, screens: &Screens<'_>) {
    let field = name(payload, "field");
    if field.is_empty() || out.fields.len() >= MAX_FIELDS {
        return;
    }
    let path = payload
        .and_then(|p| p.get("path"))
        .and_then(Value::as_str)
        .unwrap_or("/");
    let ms = payload
        .and_then(|p| p.get("ms"))
        .and_then(Value::as_f64)
        .map_or(0, |ms| (ms.max(0.0) as u64).min(MAX_FIELD_MS));
    out.fields.push(ReplayField {
        path: screens.of(path),
        form: name(payload, "form"),
        field,
        ms: ms as u32,
        filled: payload
            .and_then(|p| p.get("filled"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        at,
        cont: flag(payload, "cont"),
    });
}

fn add_submit(out: &mut Marks, payload: Option<&Value>, screens: &Screens<'_>) {
    if out.submits.len() >= MAX_SUBMITS {
        return;
    }
    let path = payload
        .and_then(|p| p.get("path"))
        .and_then(Value::as_str)
        .unwrap_or("/");
    out.submits.push(ReplaySubmit {
        path: screens.of(path),
        form: name(payload, "form"),
        done: flag(payload, "done"),
    });
}

/// The tags, field visits and submits in one chunk's events.
pub fn marks(events: &[Value], screens: &Screens<'_>) -> Marks {
    let mut out = Marks::default();
    for event in events {
        let Some((tag, payload)) = custom_payload(event) else {
            continue;
        };
        let at = event.get("timestamp").and_then(Value::as_i64).unwrap_or(0);
        match tag {
            "oxy-tags" => add_tags(&mut out, payload),
            "oxy-field" => add_field(&mut out, payload, at, screens),
            "oxy-form" => add_submit(&mut out, payload, screens),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn custom(tag: &str, payload: Value, ts: i64) -> Value {
        json!({ "type": 5, "timestamp": ts, "data": { "tag": tag, "payload": payload } })
    }

    #[test]
    fn tags_are_key_value_bounded_and_each_kept_once() {
        let long = "x".repeat(300);
        let events = vec![
            custom(
                "oxy-tags",
                json!({ "tags": { "store": "7", "manager": true, "shift": 2 } }),
                1,
            ),
            custom(
                "oxy-tags",
                json!({ "tags": { "store": "7", "bad key": "x", "note": long, "empty": " ", "obj": {} } }),
                2,
            ),
        ];
        let mut tags = marks(&events, &Screens::new("/", &[])).tags;
        tags.sort();
        let note = format!("note={}", "x".repeat(MAX_TAG_VALUE));
        assert_eq!(tags, ["manager=true", note.as_str(), "shift=2", "store=7"]);
    }

    #[test]
    fn at_most_twenty_tags_are_kept() {
        let many: serde_json::Map<String, Value> =
            (0..40).map(|i| (format!("k{i}"), json!(i))).collect();
        let m = marks(
            &[custom("oxy-tags", json!({ "tags": many }), 1)],
            &Screens::new("/", &[]),
        );
        assert_eq!(m.tags.len(), MAX_TAGS);
    }

    #[test]
    fn a_field_visit_keeps_its_screen_form_time_and_whether_it_held_something() {
        let events = vec![
            custom(
                "oxy-field",
                json!({ "path": "/customer-apps/acme/ops/temps?x=1", "form": "log", "field": "temperature", "ms": 4200.7, "filled": true }),
                10,
            ),
            custom(
                "oxy-field",
                json!({ "path": "/temps", "form": "", "field": "note", "ms": -5, "value": "secret" }),
                11,
            ),
            custom("oxy-field", json!({ "path": "/temps", "field": "" }), 12),
            custom("oxy-form", json!({ "path": "/temps", "form": "log" }), 13),
        ];
        let m = marks(&events, &Screens::new("/customer-apps/acme/ops/", &[]));
        assert_eq!(m.fields.len(), 2, "a field with no name is dropped");
        assert_eq!(
            m.fields[0],
            ReplayField {
                path: "/temps".into(),
                form: "log".into(),
                field: "temperature".into(),
                ms: 4200,
                filled: true,
                at: 10,
                cont: false,
            }
        );
        assert_eq!((m.fields[1].ms, m.fields[1].filled), (0, false));
        assert_eq!(
            m.submits,
            vec![ReplaySubmit {
                path: "/temps".into(),
                form: "log".into(),
                done: false,
            }]
        );
    }

    /// The phone locked mid-field: the visit went on in a second segment
    /// (`cont: 1`), which the index keeps as a continuation, not a new visit.
    #[test]
    fn a_continued_field_visit_is_marked_as_one() {
        let screens = Screens::new("/", &[]);
        let events = vec![
            custom(
                "oxy-field",
                json!({ "path": "/waste", "field": "Quantity", "ms": 900, "filled": false }),
                1,
            ),
            custom(
                "oxy-field",
                json!({ "path": "/waste", "field": "Quantity", "ms": 2100, "filled": true, "cont": 1 }),
                2,
            ),
            custom(
                "oxy-field",
                json!({ "path": "/waste", "field": "Note", "ms": 10, "cont": "yes" }),
                3,
            ),
        ];
        let conts: Vec<bool> = marks(&events, &screens)
            .fields
            .iter()
            .map(|f| f.cont)
            .collect();
        assert_eq!(conts, [false, true, false], "only 1 or true continues");
    }

    /// An app that saves without a `<form>` says so with `formDone`; the
    /// submit keeps that it came from the app.
    #[test]
    fn a_form_the_app_said_was_done_is_marked_done() {
        let events = vec![
            custom(
                "oxy-form",
                json!({ "path": "/waste", "form": "", "done": 1 }),
                1,
            ),
            custom("oxy-form", json!({ "path": "/waste", "form": "log" }), 2),
        ];
        let submits = marks(&events, &Screens::new("/", &[])).submits;
        assert_eq!(
            submits.iter().map(|s| s.done).collect::<Vec<_>>(),
            [true, false]
        );
    }

    #[test]
    fn other_events_and_other_custom_tags_are_ignored() {
        let events = vec![
            json!({ "type": 3, "timestamp": 1, "data": { "source": 2 } }),
            custom("oxy-click", json!({ "x": 1 }), 2),
        ];
        assert_eq!(marks(&events, &Screens::new("/", &[])), Marks::default());
    }
}
