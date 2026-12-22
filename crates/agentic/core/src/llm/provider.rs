use std::pin::Pin;

use async_trait::async_trait;
use futures_core::Stream;
use serde_json::Value;

use crate::tools::ToolDef;

use super::{Chunk, ContentBlock, LlmError, ResponseSchema, ThinkingConfig};

/// One request for [`LlmProvider::stream_without_tool_calls`]: the arguments
/// of [`LlmProvider::stream`] less the response schema, which such a call
/// never carries.
#[derive(Clone, Copy)]
pub struct StreamRequest<'a> {
    pub system: &'a str,
    pub system_date_suffix: &'a str,
    pub messages: &'a [Value],
    pub tools: &'a [ToolDef],
    pub thinking: &'a ThinkingConfig,
    pub max_tokens_override: Option<u32>,
}

// ── LlmProvider trait ─────────────────────────────────────────────────────────

/// Abstraction over LLM providers (Anthropic, OpenAI, …).
///
/// Implement this to plug a new model family into `agentic_llm::LlmClient`.
///
/// [`stream`] returns a pinned [`Stream`] of [`Chunk`] items, consuming the
/// provider's SSE response.  The message-formatting helpers are called by
/// `agentic_llm::LlmClient::run_with_tools` to build the conversation history.
///
/// [`stream`]: LlmProvider::stream
#[async_trait]
pub trait LlmProvider: Send + Sync {
    /// Open a streaming connection to the LLM and return a [`Chunk`] stream.
    ///
    /// `system` is the system prompt.  `messages` is the full conversation
    /// history in provider-native JSON format — including any thinking blocks
    /// from previous turns that must be preserved verbatim.
    ///
    /// When `response_schema` is `Some`, the provider injects constrained
    /// decoding so the final reply is guaranteed to match the schema:
    /// - Anthropic: a synthetic tool is appended and `tool_choice` is set.
    /// - OpenAI: `response_format` with `json_schema`/`strict` is added.
    ///
    /// `max_tokens_override`, when `Some`, takes precedence over the
    /// provider's default (`ThinkingConfig`-derived) `max_tokens` value.
    ///
    /// `system_date_suffix`, when non-empty, is a dynamic addendum to the
    /// system prompt that must NOT be part of the prompt-cache prefix.
    /// Anthropic emits it as a separate uncached system content block;
    /// other providers concatenate it onto the system string.
    #[allow(clippy::too_many_arguments)]
    async fn stream(
        &self,
        system: &str,
        system_date_suffix: &str,
        messages: &[Value],
        tools: &[ToolDef],
        thinking: &ThinkingConfig,
        response_schema: Option<&ResponseSchema>,
        max_tokens_override: Option<u32>,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<Chunk, LlmError>> + Send>>, LlmError>;

    /// [`stream`](Self::stream), with the model barred from calling any of
    /// `r.tools`. It still sees them, so a conversation holding tool calls
    /// stays valid and the request keeps its cached tools prefix, but it must
    /// answer in text. Anthropic sends `tool_choice: none`. The default sends
    /// the request as `stream` would (the OpenAI providers keep it), so a
    /// caller must still treat a tool call in the reply as a refusal.
    async fn stream_without_tool_calls(
        &self,
        r: StreamRequest<'_>,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<Chunk, LlmError>> + Send>>, LlmError> {
        let (system, suffix, messages, tools) =
            (r.system, r.system_date_suffix, r.messages, r.tools);
        (self.stream(
            system,
            suffix,
            messages,
            tools,
            r.thinking,
            None,
            r.max_tokens_override,
        ))
        .await
    }

    /// [`stream`](Self::stream) for a request that is the whole conversation:
    /// `message`, one user message, with no tools, no thinking and no turn
    /// after it. Nothing re-sends the message, so a provider that places
    /// prompt-cache breakpoints caches only the system prompt here; a cache
    /// entry on the message would be written (Anthropic: 1.25x input) and
    /// never read. The default sends the request as `stream` would.
    async fn stream_one_shot(
        &self,
        system: &str,
        message: &Value,
        response_schema: Option<&ResponseSchema>,
        max_tokens_override: Option<u32>,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<Chunk, LlmError>> + Send>>, LlmError> {
        let messages = std::slice::from_ref(message);
        (self.stream(
            system,
            "",
            messages,
            &[],
            &ThinkingConfig::Off,
            response_schema,
            max_tokens_override,
        ))
        .await
    }

    /// Serialise `blocks` as a provider-native assistant message JSON value.
    ///
    /// Called by `run_with_tools` to append the assistant turn (including
    /// thinking blocks) to the conversation before the next user turn.
    fn assistant_message(&self, blocks: &[ContentBlock]) -> Value;

    /// Produce the provider-native user message(s) that carry tool results.
    ///
    /// Returns one or more message values to push onto the conversation.
    /// Anthropic batches all results into a single user message; OpenAI
    /// emits one `"tool"` role message per result.
    ///
    /// Each entry in `results` is `(tool_use_id, content, is_error)`.
    fn tool_result_messages(&self, results: &[(String, String, bool)]) -> Vec<Value>;

    /// What this provider's API would refuse in `schema`, an author's response
    /// schema, in the platform's own words, one entry per problem; empty when
    /// the schema is accepted. `path` names the schema's root in each entry.
    ///
    /// Only OpenAI's own API refuses. The default finds nothing, so every other
    /// provider (Anthropic, which adapts the schema itself, and the
    /// OpenAI-compatible backends, which differ) is sent it as written.
    fn response_schema_refusals(&self, _schema: &Value, _path: &str) -> Vec<String> {
        Vec::new()
    }

    /// The model identifier used by this provider (e.g. `"claude-sonnet-4-6"`).
    fn model_name(&self) -> &str;

    /// `gen_ai.provider.name` for the span around every call: a semconv
    /// well-known value (`anthropic`, `openai`, `azure.ai.openai`, …) or a
    /// custom one. Defaults to `"custom"` for providers that do not say.
    fn provider_name(&self) -> &str {
        "custom"
    }

    /// The base URL the provider talks to, for `server.address` /
    /// `server.port`. `None` when the provider has no fixed endpoint.
    fn endpoint(&self) -> Option<&str> {
        None
    }
}
