//! What an inference span must not record of a request it otherwise records
//! in full: a caller's private text inside the system prompt (a user's memory
//! notes), the arguments of named tools (the note a `remember` call writes),
//! or every content attribute (a call whose whole prompt is private). The
//! model is sent the request unchanged; only the span's copy is redacted.
//!
//! Moved to agentic-core (domain R7) with [`super::GenAiContext`], which holds
//! it; the span code that reads it stays in `agentic_llm::genai`.
//!
//! Shared ([`TraceRedaction`] is a handle), because a caller can learn what
//! is private only after the client is built: a react run adds its notes
//! section when its memory is loaded.

use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::Value;

/// The marker a redacted tool call's arguments are recorded as.
pub const OMITTED_ARGUMENTS: &str = "[omitted]";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Rules {
    /// Exact text, and the marker the span records in its place.
    texts: Vec<(String, String)>,
    /// Tools whose call arguments the span never records.
    tool_args: Vec<String>,
    /// Record no system prompt, input or output content at all.
    all: bool,
}

/// A handle to the redaction rules of every span its client opens. Empty by
/// default, so a client nobody configured records what it always did.
#[derive(Default, Clone)]
pub struct TraceRedaction(Arc<Mutex<Rules>>);

impl TraceRedaction {
    /// Records `marker` wherever `text` appears in the system prompt or in a
    /// message's text. Empty text is ignored.
    pub fn omit_text(&self, text: impl Into<String>, marker: impl Into<String>) {
        let text = text.into();
        if !text.is_empty() {
            self.lock().texts.push((text, marker.into()));
        }
    }

    /// Records [`OMITTED_ARGUMENTS`] for the arguments of every call to
    /// `tool`, in the input history and in the response.
    pub fn omit_tool_args(&self, tool: &str) {
        let mut rules = self.lock();
        if !rules.tool_args.iter().any(|t| t == tool) {
            rules.tool_args.push(tool.to_string());
        }
    }

    /// Records none of the request's or the response's content.
    pub fn omit_all(&self) {
        self.lock().all = true;
    }

    /// The system prompt as the span records it.
    pub fn system(&self, system: &str) -> String {
        let rules = self.lock();
        match rules.all {
            true => String::new(),
            false => replace_texts(system, &rules.texts),
        }
    }

    /// The input messages as the span records them: text redacted in every
    /// string, and a redacted tool's arguments replaced, whatever the
    /// provider's shape (`{name, input}`, `{name, arguments}`, or a
    /// `function` object holding them).
    pub fn messages(&self, messages: &[Value]) -> Vec<Value> {
        let rules = self.lock().clone();
        if rules.all {
            return Vec::new();
        }
        let mut out = messages.to_vec();
        for m in &mut out {
            redact_value(m, &rules);
        }
        out
    }

    /// [`Self::messages`] serialized, without copying the history when there
    /// is nothing to redact (every FSM call).
    pub fn messages_json(&self, messages: &[Value]) -> String {
        let nothing = {
            let rules = self.lock();
            !rules.all && rules.texts.is_empty() && rules.tool_args.is_empty()
        };
        let json = match nothing {
            true => serde_json::to_string(messages),
            false => serde_json::to_string(&self.messages(messages)),
        };
        json.unwrap_or_default()
    }

    /// A response tool call's arguments as the span records them.
    pub fn tool_input(&self, name: &str, input: &Value) -> Value {
        let rules = self.lock();
        if rules.tool_args.iter().any(|t| t == name) {
            Value::String(OMITTED_ARGUMENTS.into())
        } else {
            input.clone()
        }
    }

    /// The response text as the span records it.
    pub fn output_text(&self, text: &str) -> String {
        replace_texts(text, &self.lock().texts)
    }

    /// Response text as an `llm.output` event records it: redacted, and
    /// empty when no content is recorded.
    pub fn recorded_text(&self, text: &str) -> String {
        match self.omits_all() {
            true => String::new(),
            false => self.output_text(text),
        }
    }

    /// Whether the span records no content at all.
    pub fn omits_all(&self) -> bool {
        self.lock().all
    }

    fn lock(&self) -> MutexGuard<'_, Rules> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl std::fmt::Debug for TraceRedaction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let rules = self.lock();
        f.debug_struct("TraceRedaction")
            .field("texts", &rules.texts.len())
            .field("tool_args", &rules.tool_args)
            .field("all", &rules.all)
            .finish()
    }
}

/// Two handles are equal when their rules are, so a `GenAiContext` still
/// compares by what it records.
impl PartialEq for TraceRedaction {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || *self.lock() == *other.lock()
    }
}

impl Eq for TraceRedaction {}

fn replace_texts(s: &str, texts: &[(String, String)]) -> String {
    let mut out = s.to_string();
    for (text, marker) in texts {
        if out.contains(text.as_str()) {
            out = out.replace(text.as_str(), marker);
        }
    }
    out
}

fn redact_value(v: &mut Value, rules: &Rules) {
    match v {
        Value::String(s) => {
            if rules.texts.iter().any(|(t, _)| s.contains(t.as_str())) {
                *s = replace_texts(s, &rules.texts);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|i| redact_value(i, rules)),
        Value::Object(map) => {
            let named = map.get("name").and_then(Value::as_str);
            if named.is_some_and(|n| rules.tool_args.iter().any(|t| t == n)) {
                for key in ["input", "arguments"] {
                    if let Some(args) = map.get_mut(key) {
                        *args = Value::String(OMITTED_ARGUMENTS.into());
                    }
                }
            }
            map.values_mut().for_each(|x| redact_value(x, rules));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn empty_rules_record_everything() {
        let r = TraceRedaction::default();
        assert_eq!(r.system("sys"), "sys");
        let msgs = vec![json!({"role": "user", "content": "hi"})];
        assert_eq!(r.messages(&msgs), msgs);
    }

    #[test]
    fn a_text_is_replaced_in_the_system_and_in_messages() {
        let r = TraceRedaction::default();
        r.omit_text(
            "- [n1] fiscal year starts in April\n",
            "[memory notes omitted: 1]",
        );
        let system = "rules\n\n- [n1] fiscal year starts in April\n\nmore";
        assert_eq!(r.system(system), "rules\n\n[memory notes omitted: 1]\nmore");
        let msgs = vec![json!({"content": [{"text": system}]})];
        let out = serde_json::to_string(&r.messages(&msgs)).unwrap();
        assert!(!out.contains("April"), "{out}");
    }

    #[test]
    fn a_tool_s_arguments_are_omitted_in_every_provider_shape() {
        let r = TraceRedaction::default();
        r.omit_tool_args("remember");
        let msgs = vec![
            json!({"role": "assistant", "content": [
                {"type": "tool_use", "id": "a", "name": "remember", "input": {"text": "secret"}},
                {"type": "tool_use", "id": "b", "name": "query", "input": {"sql": "select 1"}}
            ]}),
            json!({"type": "function_call", "name": "remember", "arguments": "{\"text\":\"secret\"}"}),
            json!({"tool_calls": [{"function": {"name": "remember", "arguments": "{\"text\":\"secret\"}"}}]}),
        ];
        let out = serde_json::to_string(&r.messages(&msgs)).unwrap();
        assert!(!out.contains("secret"), "{out}");
        assert!(out.contains("select 1"), "{out}");
        assert_eq!(
            r.tool_input("remember", &json!({"text": "secret"})),
            json!(OMITTED_ARGUMENTS)
        );
        assert_eq!(
            r.tool_input("query", &json!({"sql": "x"})),
            json!({"sql": "x"})
        );
    }

    #[test]
    fn omit_all_records_no_content() {
        let r = TraceRedaction::default();
        r.omit_all();
        assert_eq!(r.system("sys"), "");
        assert!(r.messages(&[json!({"content": "notes"})]).is_empty());
        assert!(r.omits_all());
    }

    #[test]
    fn a_clone_shares_its_rules() {
        let r = TraceRedaction::default();
        let shared = r.clone();
        shared.omit_text("x", "y");
        assert_eq!(r.system("x"), "y");
    }
}
