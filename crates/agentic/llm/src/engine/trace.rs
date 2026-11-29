//! The `llm.usage` / `llm.output` events `run_with_tools` emits per round
//! (`client/tool_loop.rs`), with the same names and fields, so a react run
//! reads like an FSM run in the trace detail view. Emitted inside the
//! inference span, one pair per provider stream.

use super::fold::Folded;
use crate::client::LLM_OUTPUT_PREVIEW_MAX_CHARS;
use crate::genai::TraceRedaction;

/// `redact` is the client's `GenAiContext::redact`: the `llm.output` text is
/// recorded through it, as the span's `gen_ai.output.messages` is.
pub(super) fn record_round(f: &Folded, model: &str, duration_ms: u64, redact: &TraceRedaction) {
    let u = &f.usage;
    tracing::info!(
        name: "llm.usage",
        is_visible = true,
        prompt_tokens = u.input_tokens as i64,
        completion_tokens = u.output_tokens as i64,
        total_tokens = (u.input_tokens + u.output_tokens) as i64,
        cache_creation_tokens = u.cache_creation_input_tokens as i64,
        cache_read_tokens = u.cache_read_input_tokens as i64,
        model = %model,
        duration_ms = duration_ms,
        stop_reason = %format!("{:?}", u.stop_reason),
    );
    let names: Vec<&str> = f.tool_calls.iter().map(|tc| tc.name.as_str()).collect();
    tracing::info!(
        name: "llm.output",
        is_visible = true,
        text = %preview(&redact.recorded_text(&f.text)),
        tool_calls = %serde_json::to_string(&names).unwrap_or_default(),
    );
}

/// `text` cut at a char boundary, with its full length noted when cut.
fn preview(text: &str) -> String {
    if text.len() <= LLM_OUTPUT_PREVIEW_MAX_CHARS {
        return text.to_string();
    }
    let cut = text
        .char_indices()
        .take_while(|(i, _)| *i < LLM_OUTPUT_PREVIEW_MAX_CHARS)
        .last()
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    format!("{}… ({} chars)", &text[..cut], text.len())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tracing::field::{Field, Visit};
    use tracing_subscriber::layer::{Context, SubscriberExt};
    use tracing_subscriber::{Layer, Registry};

    use super::*;

    /// The `text` field of every `llm.output` event.
    #[derive(Default, Clone)]
    struct Outputs(Arc<Mutex<Vec<String>>>);

    struct Text<'a>(&'a mut Option<String>);
    impl Visit for Text<'_> {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            if field.name() == "text" {
                *self.0 = Some(format!("{value:?}"));
            }
        }
        fn record_str(&mut self, field: &Field, value: &str) {
            if field.name() == "text" {
                *self.0 = Some(value.to_string());
            }
        }
    }

    impl<S: tracing::Subscriber> Layer<S> for Outputs {
        fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
            if event.metadata().name() != "llm.output" {
                return;
            }
            let mut text = None;
            event.record(&mut Text(&mut text));
            self.0.lock().unwrap().extend(text);
        }
    }

    const SECTION: &str =
        "What you learned in earlier runs:\n- [n1] the fiscal year starts in April\n";

    /// `record_round` over a reply that quotes the notes section, under
    /// `redact`: the `llm.output` texts recorded.
    fn recorded(redact: &TraceRedaction) -> Vec<String> {
        let outputs = Outputs::default();
        let subscriber = Registry::default().with(outputs.clone());
        let _guard = tracing::subscriber::set_default(subscriber);
        let f = Folded {
            text: format!("Using what I know:\n{SECTION}Revenue rose."),
            ..Folded::default()
        };
        record_round(&f, "model", 5, redact);
        outputs.0.lock().unwrap().clone()
    }

    #[test]
    fn llm_output_records_the_notes_marker_not_the_notes() {
        let redact = TraceRedaction::default();
        redact.omit_text(SECTION, "[memory notes omitted: 1]");
        let texts = recorded(&redact);
        assert_eq!(texts.len(), 1, "{texts:?}");
        assert!(!texts[0].contains("April"), "{}", texts[0]);
        assert_eq!(
            texts[0],
            "Using what I know:\n[memory notes omitted: 1]Revenue rose."
        );
    }

    #[test]
    fn llm_output_with_no_redaction_records_the_text_whole() {
        let texts = recorded(&TraceRedaction::default());
        assert_eq!(
            texts,
            vec![format!("Using what I know:\n{SECTION}Revenue rose.")]
        );
    }

    #[test]
    fn llm_output_records_no_text_when_all_content_is_omitted() {
        let redact = TraceRedaction::default();
        redact.omit_all();
        assert_eq!(recorded(&redact), vec![String::new()]);
    }
}
