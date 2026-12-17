//! What a model call used, read off the provider's own answer: the JSON of a
//! non-streaming reply, or the server-sent events of a streaming one. Counts
//! and the model's name only; the text passes by and is never kept.

use agentic_core::llm::LlmCallUsage;
use serde_json::Value;

/// A line of server-sent events longer than this is dropped unread, so a
/// stream with no newlines cannot grow the buffer.
const MAX_LINE: usize = 1024 * 1024;

/// The counts seen so far.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UsageTap {
    model: Option<String>,
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    seen: bool,
    buffer: Vec<u8>,
}

impl UsageTap {
    /// Fold in one `usage` object. Later values replace earlier: a stream's
    /// `message_delta` carries the running total.
    fn absorb(&mut self, usage: &Value) {
        let field = |name: &str| usage.get(name).and_then(Value::as_u64);
        for (slot, name) in [
            (&mut self.input, "input_tokens"),
            (&mut self.output, "output_tokens"),
            (&mut self.cache_read, "cache_read_input_tokens"),
            (&mut self.cache_write, "cache_creation_input_tokens"),
        ] {
            if let Some(n) = field(name) {
                *slot = n;
                self.seen = true;
            }
        }
    }

    fn absorb_message(&mut self, message: &Value) {
        if let Some(model) = message.get("model").and_then(Value::as_str) {
            self.model = Some(model.to_string());
        }
        if let Some(usage) = message.get("usage") {
            self.absorb(usage);
        }
    }

    /// A non-streaming reply's whole body.
    pub fn from_body(body: &[u8]) -> Self {
        let mut tap = Self::default();
        if let Ok(value) = serde_json::from_slice::<Value>(body) {
            tap.absorb_message(&value);
        }
        tap
    }

    /// The next bytes of a stream.
    pub fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if b == b'\n' {
                let line = std::mem::take(&mut self.buffer);
                self.line(&line);
            } else if self.buffer.len() < MAX_LINE {
                self.buffer.push(b);
            }
        }
    }

    fn line(&mut self, line: &[u8]) {
        let Some(data) = line.strip_prefix(b"data:") else {
            return;
        };
        let Ok(event) = serde_json::from_slice::<Value>(data.trim_ascii()) else {
            return;
        };
        match event.get("type").and_then(Value::as_str) {
            Some("message_start") => {
                if let Some(message) = event.get("message") {
                    self.absorb_message(message);
                }
            }
            Some("message_delta") => {
                if let Some(usage) = event.get("usage") {
                    self.absorb(usage);
                }
            }
            _ => {}
        }
    }

    /// Whether the provider reported any count.
    pub fn saw_usage(&self) -> bool {
        self.seen
    }

    /// The record for a call: `failed` when it did not answer. `asked` is the
    /// model the request named, used when the provider reported none.
    pub fn into_usage(self, asked: &str, failed: bool) -> LlmCallUsage {
        let model = self.model.unwrap_or_else(|| asked.to_string());
        if failed {
            return LlmCallUsage::failed(&model);
        }
        LlmCallUsage {
            model,
            failed: false,
            input_tokens: self.input,
            output_tokens: self.output,
            cache_read_tokens: self.cache_read,
            cache_write_tokens: self.cache_write,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STREAM: &str = "event: message_start\n\
data: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-x\",\"usage\":{\"input_tokens\":25,\"cache_read_input_tokens\":3,\"cache_creation_input_tokens\":2,\"output_tokens\":1}}}\n\n\
event: content_block_delta\n\
data: {\"type\":\"content_block_delta\",\"delta\":{\"text\":\"hi\"}}\n\n\
event: message_delta\n\
data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":42}}\n\n";

    #[test]
    fn a_non_streaming_body_gives_the_models_counts() {
        let tap = UsageTap::from_body(
            br#"{"model":"claude-x","content":[],"usage":{"input_tokens":10,"output_tokens":7}}"#,
        );
        let u = tap.into_usage("asked", false);
        assert_eq!(
            (u.model.as_str(), u.input_tokens, u.output_tokens),
            ("claude-x", 10, 7)
        );
    }

    #[test]
    fn a_stream_split_anywhere_gives_the_same_counts() {
        let whole = {
            let mut t = UsageTap::default();
            t.feed(STREAM.as_bytes());
            t
        };
        for cut in [1, 7, 60, 200, STREAM.len() - 3] {
            let mut t = UsageTap::default();
            t.feed(&STREAM.as_bytes()[..cut]);
            t.feed(&STREAM.as_bytes()[cut..]);
            assert_eq!(t, whole, "cut at {cut}");
        }
        let u = whole.into_usage("asked", false);
        assert_eq!(
            (
                u.model.as_str(),
                u.input_tokens,
                u.output_tokens,
                u.cache_read_tokens,
                u.cache_write_tokens
            ),
            ("claude-x", 25, 42, 3, 2)
        );
    }

    #[test]
    fn nothing_reported_is_not_a_count_and_a_failure_carries_none() {
        let tap = UsageTap::from_body(b"not json");
        assert!(!tap.saw_usage());
        let u = tap.into_usage("asked", true);
        assert!((u.failed, u.model.as_str(), u.input_tokens) == (true, "asked", 0));
    }

    #[test]
    fn a_line_with_no_newline_cannot_grow_the_buffer() {
        let mut t = UsageTap::default();
        t.feed(&vec![b'x'; MAX_LINE * 3]);
        assert!(t.buffer.len() <= MAX_LINE);
    }
}
