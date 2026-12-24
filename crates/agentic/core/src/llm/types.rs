use serde_json::Value;

// ── Thinking config ───────────────────────────────────────────────────────────

/// Reasoning effort level.
///
/// Originally OpenAI-only. Anthropic now takes the same idea as
/// `output_config.effort`, and on Claude 4.7+ it is the *only* graded control
/// over thinking depth -- `budget_tokens` was removed there, so this enum is
/// how a caller asks for less thinking on a current Claude model.
///
/// `XHigh` and `Max` exist because Anthropic accepts five levels. OpenAI's
/// `reasoning.effort` takes three, so the OpenAI provider clamps the top two
/// to `high` rather than sending a value that endpoint would reject.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReasoningEffort {
    Low,
    Medium,
    High,
    XHigh,
    Max,
}

impl ReasoningEffort {
    /// The level's wire name, as Anthropic's `output_config.effort` takes it.
    /// A provider that accepts fewer levels maps the enum itself (OpenAI's
    /// clamp lives with the OpenAI provider in `agentic-llm`).
    pub fn as_str(&self) -> &'static str {
        match self {
            ReasoningEffort::Low => "low",
            ReasoningEffort::Medium => "medium",
            ReasoningEffort::High => "high",
            ReasoningEffort::XHigh => "xhigh",
            ReasoningEffort::Max => "max",
        }
    }
}

/// Thinking / reasoning configuration passed to each LLM call.
///
/// The variant states what the CALLER wants. On Anthropic it is no longer a
/// compatibility choice: the provider rewrites whichever variant it is handed
/// into the shape the target model accepts, in either direction, warning once.
/// So pick the variant that says what you mean, not the one your model happens
/// to take. (The OpenAI providers pass `Effort` through and clamp its top two
/// levels; they have no equivalent translation.)
///
/// | Variant | Means | Sent natively on |
/// |---------|-------|------------------|
/// | `Disabled` | no extended thinking | any model |
/// | `Adaptive` | the model decides when and how much | Claude 4.6+ |
/// | `Manual` | a hard token ceiling | Claude 3.7 - 4.6 |
/// | `Effort` | a depth hint, five levels | Claude 4.6+ (`xhigh` 4.7+), OpenAI |
///
/// Outside a variant's native range the Anthropic provider converts: `Manual`
/// becomes `Effort` on 4.7+, `Adaptive` and `Effort` become `Manual` below 4.6,
/// and `xhigh` clamps to `high` below 4.7. Nothing below Claude 3.7 supports
/// extended thinking at all, and no rewrite helps there.
#[derive(Debug, Clone, Default)]
pub enum ThinkingConfig {
    /// No extended thinking asked for (default). The Anthropic provider leaves
    /// the `thinking` field out, which on Claude 5 models means they think
    /// adaptively; use [`ThinkingConfig::Off`] to turn thinking off there.
    #[default]
    Disabled,
    /// Thinking turned off, said explicitly. The Anthropic provider sends each
    /// model's off-switch (`disabled`, Sonnet 5.5's `between_tools`, or effort
    /// `low` where thinking cannot be turned off), and below Claude 5 the same
    /// body as `Disabled`. Other providers treat it as `Disabled`. Used by the
    /// no-tools calls (one-shot, images, plain completions).
    Off,
    /// The model decides when to think and for how long. Sends
    /// `"thinking": {"type": "adaptive"}`; below Claude 4.6, where that does
    /// not exist, the Anthropic provider sends a mid-range budget instead.
    Adaptive,
    /// A hard ceiling on thinking tokens. Sends
    /// `"thinking": {"type": "enabled", "budget_tokens": N}` -- native on
    /// Claude 3.7 through 4.6; on 4.7+ the provider converts it to an effort
    /// level, since that form is rejected there.
    Manual { budget_tokens: u32 },
    /// Graded reasoning effort.
    ///
    /// OpenAI: `"reasoning": {"effort": ...}`.
    /// Anthropic: `"thinking": {"type": "adaptive"}` plus
    /// `"output_config": {"effort": ...}` -- the only way to ask a Claude 4.7+
    /// model for less thinking, since `Manual` is rejected there.
    Effort(ReasoningEffort),
}

// ── Structured output ─────────────────────────────────────────────────────────

impl ThinkingConfig {
    /// The effort level this config carries, if any. Test/introspection helper.
    pub fn effort_level(&self) -> Option<ReasoningEffort> {
        match self {
            ThinkingConfig::Effort(e) => Some(*e),
            _ => None,
        }
    }
}

/// Describes a structured output schema for constrained LLM responses.
///
/// When set on a request, the provider uses its native constrained
/// decoding mechanism to guarantee the response matches this schema:
/// - **Anthropic**: native `output_config.format` (structured outputs API).
/// - **OpenAI**: `response_format: {type: "json_schema", ...}` with `strict: true`.
#[derive(Debug, Clone)]
pub struct ResponseSchema {
    /// Machine-readable name for the response schema (e.g. `"clarify_response"`).
    pub name: String,
    /// JSON Schema object describing the expected response shape.
    pub schema: Value,
}

// ── Content blocks ────────────────────────────────────────────────────────────

/// A parsed content block from an LLM response.
///
/// Thinking and redacted-thinking blocks store the **complete** provider-native
/// JSON object in `provider_data` so they can be passed back verbatim during
/// tool-use loops.  Callers must not inspect or mutate `provider_data`.
///
/// A turn's blocks are stored with it (`react::Turn::native`), so they go back
/// on every later request of the run, a resume included.
#[derive(Debug, Clone)]
pub enum ContentBlock {
    /// Extended thinking block.  Contains the provider's encrypted blob
    /// (Anthropic: `signature`; OpenAI: `encrypted_content`).
    /// Pass back verbatim in the next assistant turn.
    Thinking { provider_data: Value },
    /// Redacted thinking block (Claude-specific).  Opaque; pass back verbatim.
    RedactedThinking { provider_data: Value },
    /// Ordinary text output.
    Text { text: String },
    /// A tool invocation requested by the model.
    ToolUse {
        id: String,
        name: String,
        input: Value,
        /// Complete provider-native JSON for this tool call.  When present,
        /// [`LlmProvider::assistant_message`] should pass it back verbatim
        /// instead of reconstructing from the parsed fields.  This is
        /// required by the OpenAI Responses API, which expects the full
        /// output item (including `id`, `status`, etc.) in the next input.
        provider_data: Option<Value>,
    },
    /// A block of a tool the provider runs itself (Anthropic's advisor:
    /// `server_tool_use` and `advisor_tool_result`). Opaque: pass back
    /// verbatim, in stream order. Other providers never produce one.
    ServerTool { provider_data: Value },
}

// ── Streaming chunk types ─────────────────────────────────────────────────────

/// A complete tool invocation carried in a [`Chunk::ToolCall`].
///
/// Emitted once per tool call after the full input JSON has been accumulated
/// from the stream.
#[derive(Debug, Clone)]
pub struct ToolCallChunk {
    pub id: String,
    pub name: String,
    pub input: Value,
    /// Complete provider-native JSON for this tool call, stored for verbatim
    /// passback during tool-use loops.  `None` for providers that reconstruct
    /// the wire format from the parsed fields (e.g. Anthropic).
    pub provider_data: Option<Value>,
}

/// A single item in the streaming output from an [`LlmProvider`].
#[derive(Debug)]
pub enum Chunk {
    /// Human-readable thinking text (Anthropic thinking block / OpenAI
    /// reasoning summary).  May arrive in multiple chunks.  Encrypted blobs
    /// are emitted separately as [`Chunk::RawBlock`].
    ThinkingSummary(String),
    /// A content text token.
    Text(String),
    /// A complete tool call, emitted after the full input JSON is received.
    ToolCall(ToolCallChunk),
    /// An opaque provider blob (encrypted thinking / signature) that must be
    /// passed back verbatim in tool continuation turns.
    RawBlock(ContentBlock),
    /// The stream finished; carries total token usage.
    Done(Usage),
}

// ── Output types ──────────────────────────────────────────────────────────────

/// Why the model stopped generating.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum StopReason {
    /// Normal completion — the model emitted a stop token.
    #[default]
    EndTurn,
    /// The response was truncated because `max_tokens` was reached.
    MaxTokens,
    /// The model elected to use a tool.
    ToolUse,
    /// A provider-run tool (the advisor) is still pending: resend with this
    /// response appended as the assistant message, adding no user message.
    PauseTurn,
}

/// Token usage reported by the provider for a single completion.
#[derive(Debug, Clone, Default)]
pub struct Usage {
    pub input_tokens: usize,
    pub output_tokens: usize,
    /// Tokens written to the prompt cache on this call (Anthropic only).
    /// Charged at 1.25× base for 5m TTL.  Zero on providers without
    /// caching support.
    pub cache_creation_input_tokens: usize,
    /// Tokens read from the prompt cache on this call (Anthropic only).
    /// Charged at 0.1× base.  Zero on providers without caching support.
    pub cache_read_input_tokens: usize,
    /// Why the model stopped; populated by provider stream parsers.
    pub stop_reason: StopReason,
    /// Advisor calls inside this completion, billed at the advisor model's
    /// rates and NOT included in the token fields above.
    pub advisor: AdvisorUsage,
}

/// Tokens of the advisor calls in one completion (Anthropic's
/// `usage.iterations` entries of type `advisor_message`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AdvisorUsage {
    pub calls: u32,
    /// The advisor model, as the provider reported it; empty with no calls.
    pub model: String,
    pub input_tokens: usize,
    pub output_tokens: usize,
    pub cache_creation_input_tokens: usize,
    pub cache_read_input_tokens: usize,
}

impl AdvisorUsage {
    /// Adds `other`'s calls and tokens; keeps the first model seen.
    pub fn add(&mut self, other: &AdvisorUsage) {
        self.calls += other.calls;
        if self.model.is_empty() {
            self.model.clone_from(&other.model);
        }
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cache_creation_input_tokens += other.cache_creation_input_tokens;
        self.cache_read_input_tokens += other.cache_read_input_tokens;
    }
}
