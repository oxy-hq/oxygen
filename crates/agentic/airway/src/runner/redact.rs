//! Scrubbing this run's secrets out of what the runner sends back.
//!
//! The parent resolved them into the spec, so a connector's error or an event
//! can carry one verbatim (a connection string in a refusal, a token in a
//! URL). Events, logs and the outcome's error reach the run's stream and the
//! UI; the state store's calls are not scrubbed, since they carry the engine's
//! own state to the worker's database, not to a person.

use serde_json::Value;

use super::wire::Secrets;

/// A value shorter than this is not scrubbed: replacing a two-letter value
/// everywhere it occurs would mangle every message and hide nothing.
const MIN_SCRUBBED_LEN: usize = 4;

pub(crate) struct Redactor {
    /// `(value, replacement)`, longest value first, so a secret containing
    /// another is replaced whole.
    values: Vec<(String, String)>,
}

impl Redactor {
    pub(crate) fn new(secrets: &Secrets) -> Self {
        let mut values: Vec<(String, String)> = secrets
            .0
            .iter()
            .filter(|(_, value)| value.len() >= MIN_SCRUBBED_LEN)
            .map(|(name, value)| (value.clone(), format!("[secret {name}]")))
            .collect();
        values.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        Self { values }
    }

    pub(crate) fn scrub(&self, text: &str) -> String {
        self.values
            .iter()
            .fold(text.to_string(), |text, (value, replacement)| {
                text.replace(value.as_str(), replacement)
            })
    }

    /// Every string in `value`, keys left as they are.
    pub(crate) fn scrub_json(&self, value: &mut Value) {
        if self.values.is_empty() {
            return;
        }
        match value {
            Value::String(text) => *text = self.scrub(text),
            Value::Array(items) => items.iter_mut().for_each(|item| self.scrub_json(item)),
            Value::Object(map) => map.values_mut().for_each(|item| self.scrub_json(item)),
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::*;

    fn redactor(pairs: &[(&str, &str)]) -> Redactor {
        let map: BTreeMap<String, String> = pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        Redactor::new(&Secrets(map))
    }

    #[test]
    fn a_secret_is_named_not_shown() {
        let r = redactor(&[("pg", "postgres://u:hunter22@db.example.com/x")]);
        assert_eq!(
            r.scrub("connect to postgres://u:hunter22@db.example.com/x failed"),
            "connect to [secret pg] failed"
        );
    }

    #[test]
    fn the_longer_secret_wins_where_one_contains_another() {
        let r = redactor(&[("pass", "hunter22"), ("dsn", "u:hunter22@host")]);
        assert_eq!(r.scrub("at u:hunter22@host"), "at [secret dsn]");
        assert_eq!(r.scrub("pw hunter22"), "pw [secret pass]");
    }

    #[test]
    fn a_short_value_is_left_alone() {
        let r = redactor(&[("id", "abc")]);
        assert_eq!(r.scrub("abc"), "abc");
    }

    #[test]
    fn every_string_in_an_event_is_scrubbed() {
        let r = redactor(&[("token", "s3cr3t-token")]);
        let mut event = json!({
            "event_type": "pipeline_error",
            "error": "401 for s3cr3t-token",
            "nested": [{"url": "https://x/?t=s3cr3t-token"}, 7],
        });
        r.scrub_json(&mut event);
        assert_eq!(event["error"], json!("401 for [secret token]"));
        assert_eq!(
            event["nested"][0]["url"],
            json!("https://x/?t=[secret token]")
        );
        assert_eq!(event["nested"][1], json!(7));
        assert_eq!(event["event_type"], json!("pipeline_error"));
    }
}
