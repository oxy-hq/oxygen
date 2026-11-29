//! OpenTelemetry **GenAI semantic conventions** for every model call.
//!
//! One span per HTTP round against a provider, named `chat <model>` for the
//! OTel exporter (`otel.name`) while the product observability layer keeps
//! its own vocabulary on the same span (`oxy.name = "llm.call"`,
//! `oxy.span_type = "llm"`). The two never disagree because they are one
//! span: what HyperDX sees as `gen_ai.usage.output_tokens` is what the tenant
//! Traces console sums as cost.
//!
//! The attribute names are pinned to
//! `open-telemetry/semantic-conventions-genai@94f432d7126f` (status:
//! *Development*, no tagged release yet — so a rename upstream is a deliberate
//! edit here, never an implicit one). Everything **Required** and
//! **Recommended** for an inference span is emitted when the provider knows
//! it. The content attributes the convention marks **Opt-In**
//! (`gen_ai.input.messages`, `gen_ai.system_instructions`,
//! `gen_ai.output.messages`) are **always** recorded, tool-call arguments and
//! tool results included: "what did the model see, and what did it ask the
//! tool to run" is the question an LLM span exists to answer, and a span that
//! can only say *that* a call happened cannot answer it. The one exception
//! is what the caller marks private on [`GenAiContext::redact`]
//! ([`TraceRedaction`]: a react run's memory notes, the memory merge): the span
//! records a marker in its place, and the model is sent it unchanged. Each
//! attribute is capped at [`CONTENT_MAX_BYTES`]. A failed request records the provider's
//! message on `oxy.error.message` beside the low-cardinality `error.type`.
//!
//! [`observe`] is the only place usage, finish reason, time-to-first-chunk and
//! the error class are recorded, so the three call sites in [`LlmClient`]
//! cannot drift apart.
//!
//! [`LlmClient`]: crate::LlmClient

use std::pin::Pin;
use std::time::Instant;

use futures_core::Stream;
use tracing::{Span, field::Empty};

use crate::{Chunk, LlmError, LlmProvider, StopReason, ToolCallChunk, Usage};

/// `gen_ai.operation.name` for every call this crate makes: all three
/// providers speak a chat-completion shaped API, tool calls included.
pub const OPERATION_CHAT: &str = "chat";

/// Upper bound on a captured content attribute, so one span never carries a
/// multi-megabyte history (a tool result can be a page of rows).
pub const CONTENT_MAX_BYTES: usize = 64 * 1024;

/// A chunk stream as returned by [`LlmProvider::stream`].
pub type ChunkStream = Pin<Box<dyn Stream<Item = Result<Chunk, LlmError>> + Send>>;

/// Who is asking, for per-tenant accounting and conversation correlation.
///
/// Every field is optional: the client is built in several places and not
/// all of them know the run. Set what is known with
/// [`LlmClient::with_genai_context`](crate::LlmClient::with_genai_context);
/// absent fields are simply not recorded.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct GenAiContext {
    /// `gen_ai.conversation.id` — the thread / run the messages belong to.
    pub conversation_id: Option<String>,
    /// `gen_ai.agent.name` — the agent definition driving the call.
    pub agent_name: Option<String>,
    /// `oxy.org_id`, the tenant.
    pub org_id: Option<String>,
    /// `oxy.workspace_id`.
    pub workspace_id: Option<String>,
    /// `oxy.project_id`.
    pub project_id: Option<String>,
    /// What the spans must not record of the content (`redact`). Empty: all
    /// of it, as always.
    pub redact: TraceRedaction,
}

mod redact;
pub use redact::{OMITTED_ARGUMENTS, TraceRedaction};

/// What the caller is about to send, as far as the span needs to know.
pub(crate) struct InferenceRequest<'a> {
    pub system: &'a str,
    pub messages: &'a [serde_json::Value],
    pub max_tokens: Option<u32>,
    pub tool_count: usize,
    /// A response schema was attached, so the provider is constrained to
    /// JSON (`gen_ai.output.type = "json"`).
    pub structured_output: bool,
    /// Tool-loop bookkeeping; `None` on the single-shot paths.
    pub state: Option<&'a str>,
    pub round: Option<u32>,
}

/// The semconv provider name for an endpoint host, falling back to
/// `default` when the host is not one of the well-known services. A gateway
/// in front of OpenAI still speaks OpenAI's format, so the caller's default
/// is the provider it was built for, not `"unknown"`.
pub fn provider_name_for_host(host: &str, default: &'static str) -> &'static str {
    let host = host.to_ascii_lowercase();
    if host.ends_with("openai.azure.com") || host.ends_with("cognitiveservices.azure.com") {
        "azure.ai.openai"
    } else if host == "api.openai.com" {
        "openai"
    } else if host == "api.anthropic.com" {
        "anthropic"
    } else if host.ends_with("googleapis.com") {
        "gcp.gemini"
    } else if host.ends_with("amazonaws.com") {
        "aws.bedrock"
    } else {
        default
    }
}

/// [`provider_name_for_host`] applied to a URL; the default when it does not
/// parse. Providers call this once, in their constructors.
pub fn provider_name_for_url(url: &str, default: &'static str) -> &'static str {
    match server_endpoint(url) {
        Some((host, _)) => provider_name_for_host(&host, default),
        None => default,
    }
}

/// `(server.address, server.port)` for a base URL, or `None` when it does not
/// parse. The port is the URL's explicit or scheme-default port.
pub fn server_endpoint(url: &str) -> Option<(String, u16)> {
    let parsed = reqwest::Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_string();
    Some((host, parsed.port_or_known_default()?))
}

/// Build the span for one inference round. Every attribute that is recorded
/// later by [`observe`] is declared here as [`Empty`]; tracing rejects
/// records for undeclared fields.
pub(crate) fn inference_span(
    provider: &dyn LlmProvider,
    ctx: &GenAiContext,
    req: &InferenceRequest<'_>,
) -> Span {
    let model = provider.model_name();
    let span = tracing::info_span!(
        "llm_round",
        otel.name = %format!("{OPERATION_CHAT} {model}"),
        otel.kind = "client",
        otel.status_code = Empty,
        oxy.name = "llm.call",
        oxy.span_type = "llm",
        gen_ai.operation.name = OPERATION_CHAT,
        gen_ai.provider.name = provider.provider_name(),
        gen_ai.request.model = model,
        gen_ai.request.max_tokens = Empty,
        gen_ai.request.stream = true,
        gen_ai.output.type = Empty,
        gen_ai.conversation.id = Empty,
        gen_ai.agent.name = Empty,
        gen_ai.response.finish_reasons = Empty,
        // Spec attribute at the pinned commit: "Recommended if the request
        // was a streaming request", type double, seconds from the request.
        gen_ai.response.time_to_first_chunk = Empty,
        gen_ai.usage.input_tokens = Empty,
        gen_ai.usage.output_tokens = Empty,
        gen_ai.usage.cache_read.input_tokens = Empty,
        gen_ai.usage.cache_write.input_tokens = Empty,
        gen_ai.input.messages = Empty,
        gen_ai.system_instructions = Empty,
        gen_ai.output.messages = Empty,
        server.address = Empty,
        server.port = Empty,
        error.type = Empty,
        oxy.error.message = Empty,
        oxy.gen_ai.output.bytes = Empty,
        oxy.gen_ai.output.tool_calls_dropped = Empty,
        oxy.org_id = Empty,
        oxy.workspace_id = Empty,
        oxy.project_id = Empty,
        oxy.tool_count = req.tool_count as u64,
        llm.state = Empty,
        llm.round = Empty,
    );
    if let Some(max) = req.max_tokens {
        span.record("gen_ai.request.max_tokens", u64::from(max));
    }
    if req.structured_output {
        span.record("gen_ai.output.type", "json");
    }
    if let Some((host, port)) = provider.endpoint().and_then(server_endpoint) {
        span.record("server.address", host.as_str());
        span.record("server.port", u64::from(port));
    }
    if let Some(state) = req.state {
        span.record("llm.state", state);
    }
    if let Some(round) = req.round {
        span.record("llm.round", u64::from(round));
    }
    record_context(&span, ctx);
    let system = ctx.redact.system(req.system);
    span.record("gen_ai.system_instructions", truncated(&system).as_str());
    let messages = ctx.redact.messages_json(req.messages);
    span.record("gen_ai.input.messages", truncated(&messages).as_str());
    span
}

fn record_context(span: &Span, ctx: &GenAiContext) {
    if let Some(v) = &ctx.conversation_id {
        span.record("gen_ai.conversation.id", v.as_str());
    }
    if let Some(v) = &ctx.agent_name {
        span.record("gen_ai.agent.name", v.as_str());
    }
    if let Some(v) = &ctx.org_id {
        span.record("oxy.org_id", v.as_str());
    }
    if let Some(v) = &ctx.workspace_id {
        span.record("oxy.workspace_id", v.as_str());
    }
    if let Some(v) = &ctx.project_id {
        span.record("oxy.project_id", v.as_str());
    }
}

/// Wrap a provider stream so the span learns what the response was: time to
/// first chunk (measured from `started`, taken *before* the request was
/// sent, so connect, upload and provider queueing count), usage and finish
/// reason on `Done`, the error on `Err`, and the output messages once the
/// stream ends. Chunks pass through untouched.
/// `redact` is the client's [`GenAiContext::redact`]: what of the response
/// the span must not record.
pub(crate) fn observe(
    span: Span,
    started: Instant,
    inner: ChunkStream,
    redact: TraceRedaction,
) -> ChunkStream {
    Box::pin(async_stream::stream! {
        use tokio_stream::StreamExt as _;
        let mut first = true;
        // A disabled span records nothing, so it buffers nothing either.
        let capture = !span.is_disabled();
        let mut output = OutputBuffer::default();
        let mut inner = inner;
        while let Some(item) = inner.next().await {
            if first {
                first = false;
                span.record(
                    "gen_ai.response.time_to_first_chunk",
                    started.elapsed().as_secs_f64(),
                );
            }
            match &item {
                Ok(Chunk::Done(usage)) => record_usage(&span, usage),
                Ok(Chunk::Text(t)) if capture => output.push_text(t),
                Ok(Chunk::ToolCall(tc)) if capture => output.push_tool_call(tc),
                Err(e) => record_error(&span, e),
                _ => {}
            }
            yield item;
        }
        if capture {
            let out = output.finish(&redact);
            if !redact.omits_all() {
                span.record("gen_ai.output.messages", out.messages.as_str());
            }
            span.record("oxy.gen_ai.output.bytes", out.text_bytes as u64);
            if out.tool_calls_dropped > 0 {
                span.record(
                    "oxy.gen_ai.output.tool_calls_dropped",
                    out.tool_calls_dropped as u64,
                );
            }
        }
    })
}

/// What `observe` keeps of a response for `gen_ai.output.messages`.
///
/// Only [`CONTENT_MAX_BYTES`] of the attribute is ever recorded, so buffering a
/// long builder response in full just to cut it would hold megabytes per call
/// for nothing. Text stops accumulating at the cap and tool calls stop being
/// kept once the budget is spent — but the true text size and the number of
/// tool calls not kept are counted, and leave as **their own span fields**
/// (`oxy.gen_ai.output.bytes`, `oxy.gen_ai.output.tool_calls_dropped`). A
/// marker inside the attribute cannot carry them: the JSON envelope pushes a
/// capped response past the cap, and whatever cuts it removes the marker too.
#[derive(Default)]
struct OutputBuffer {
    text: String,
    text_bytes_seen: usize,
    tool_calls: Vec<ToolCallChunk>,
    tool_call_bytes: usize,
    tool_calls_dropped: usize,
}

impl OutputBuffer {
    fn push_text(&mut self, t: &str) {
        self.text_bytes_seen += t.len();
        let room = CONTENT_MAX_BYTES.saturating_sub(self.text.len());
        if room == 0 {
            return;
        }
        let take = t
            .char_indices()
            .map(|(i, c)| i + c.len_utf8())
            .take_while(|end| *end <= room)
            .last()
            .unwrap_or(0);
        self.text.push_str(&t[..take]);
    }

    fn push_tool_call(&mut self, tc: &ToolCallChunk) {
        let size = tc.name.len() + tc.input.to_string().len();
        if self.text.len() + self.tool_call_bytes + size > CONTENT_MAX_BYTES {
            self.tool_calls_dropped += 1;
            return;
        }
        self.tool_call_bytes += size;
        self.tool_calls.push(tc.clone());
    }

    fn finish(self, redact: &TraceRedaction) -> OutputAttributes {
        let tool_calls: Vec<ToolCallChunk> = (self.tool_calls.iter())
            .map(|tc| ToolCallChunk {
                input: redact.tool_input(&tc.name, &tc.input),
                ..tc.clone()
            })
            .collect();
        let json = output_messages(&redact.output_text(&self.text), &tool_calls);
        let text_capped = self.text_bytes_seen > self.text.len();
        // Valid JSON when everything kept fits and no text was cut; otherwise
        // cut at the cap with a marker that names the *response* size, not the
        // length of the envelope around what was kept.
        let messages = if !text_capped && json.len() <= CONTENT_MAX_BYTES {
            json
        } else {
            let cut = json
                .char_indices()
                .map(|(i, c)| i + c.len_utf8())
                .take_while(|end| *end <= CONTENT_MAX_BYTES)
                .last()
                .unwrap_or(0);
            format!(
                "{}… (cut at {} bytes; response text was {} bytes)",
                &json[..cut],
                CONTENT_MAX_BYTES,
                self.text_bytes_seen
            )
        };
        OutputAttributes {
            messages,
            text_bytes: self.text_bytes_seen,
            tool_calls_dropped: self.tool_calls_dropped,
        }
    }
}

/// The three values `observe` records from a finished response.
struct OutputAttributes {
    /// `gen_ai.output.messages`.
    messages: String,
    /// `oxy.gen_ai.output.bytes`: streamed text bytes, all of them.
    text_bytes: usize,
    /// `oxy.gen_ai.output.tool_calls_dropped`: tool calls past the budget.
    tool_calls_dropped: usize,
}

/// Record the failure of the request itself (before any chunk arrived).
pub(crate) fn record_error(span: &Span, err: &LlmError) {
    span.record("error.type", error_type(err));
    span.record("oxy.error.message", truncated(&err.to_string()).as_str());
    span.record("otel.status_code", "ERROR");
}

fn record_usage(span: &Span, usage: &Usage) {
    span.record("gen_ai.usage.input_tokens", usage.input_tokens as u64);
    span.record("gen_ai.usage.output_tokens", usage.output_tokens as u64);
    span.record(
        "gen_ai.usage.cache_read.input_tokens",
        usage.cache_read_input_tokens as u64,
    );
    span.record(
        "gen_ai.usage.cache_write.input_tokens",
        usage.cache_creation_input_tokens as u64,
    );
    span.record(
        "gen_ai.response.finish_reasons",
        finish_reasons_json(&usage.stop_reason).as_str(),
    );
}

/// The semconv `gen_ai.response.finish_reasons` value: a JSON array, because
/// tracing fields are scalars and the convention's type is `string[]`.
pub fn finish_reasons_json(reason: &StopReason) -> String {
    let word = match reason {
        StopReason::EndTurn => "stop",
        StopReason::MaxTokens => "length",
        StopReason::ToolUse => "tool_calls",
        // The convention has no word for a paused turn; it is not finished.
        StopReason::PauseTurn => "pause_turn",
    };
    format!("[\"{word}\"]")
}

/// `error.type`: a low-cardinality class, never the message.
pub fn error_type(err: &LlmError) -> &'static str {
    match err {
        LlmError::Http(_) => "http",
        LlmError::Transient(_) => "transient",
        LlmError::Auth(_) => "auth",
        LlmError::RateLimit { .. } => "rate_limit",
        LlmError::Parse(_) => "parse",
        LlmError::EmptyResponse { .. } => "empty_response",
        LlmError::Suspended { .. } => "suspended",
        LlmError::MaxTokensReached { .. } => "max_tokens",
        LlmError::MaxToolRoundsReached { .. } => "max_tool_rounds",
    }
}

/// `gen_ai.output.messages` in the convention's role/parts shape, built from
/// what the stream yielded: the text, and each tool call with its id, name
/// and arguments.
fn output_messages(text: &str, tool_calls: &[ToolCallChunk]) -> String {
    let mut parts: Vec<serde_json::Value> = Vec::new();
    if !text.is_empty() {
        parts.push(serde_json::json!({"type": "text", "content": text}));
    }
    for tc in tool_calls {
        parts.push(serde_json::json!({
            "type": "tool_call",
            "id": tc.id,
            "name": tc.name,
            "arguments": tc.input,
        }));
    }
    serde_json::json!([{"role": "assistant", "parts": parts}]).to_string()
}

/// Cut at a char boundary under [`CONTENT_MAX_BYTES`], marking the cut so a
/// reader knows the attribute is partial.
fn truncated(s: &str) -> String {
    if s.len() <= CONTENT_MAX_BYTES {
        return s.to_string();
    }
    let cut = s
        .char_indices()
        .take_while(|(i, _)| *i < CONTENT_MAX_BYTES)
        .last()
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    format!("{}… ({} bytes)", &s[..cut], s.len())
}

#[cfg(test)]
mod tests;
