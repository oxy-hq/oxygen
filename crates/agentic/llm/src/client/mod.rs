use std::sync::Arc;

use serde_json::{Value, json};

use super::constants::DEFAULT_MODEL;

/// Maximum number of characters included in the `llm.output` tracing preview.
/// Text beyond this limit is truncated with a count suffix to keep log lines
/// readable without losing all context for long outputs.
pub(crate) const LLM_OUTPUT_PREVIEW_MAX_CHARS: usize = 2000;
use super::genai::{self, GenAiContext, InferenceRequest};
use super::{
    AnthropicProvider, Chunk, ImageWire, LlmError, LlmProvider, OpenAiCompatProvider,
    ThinkingConfig, Usage,
};
use tracing::Instrument as _;

// ── LlmClient ─────────────────────────────────────────────────────────────────

/// High-level client over an [`LlmProvider`]: one-shot completions, and the
/// observed, metered stream [`crate::engine::LlmEngine`] runs a turn on.
///
/// Construct with [`LlmClient::new`] (defaults to [`AnthropicProvider`]) or
/// supply a custom provider via [`LlmClient::with_provider`].
///
/// # Example
///
/// ```no_run
/// # use agentic_llm::LlmClient;
/// # async fn example() -> Result<(), Box<dyn std::error::Error>> {
/// let client = LlmClient::new(std::env::var("ANTHROPIC_API_KEY")?);
/// let answer = client.complete("You are helpful.", "What is 2 + 2?").await?;
/// println!("{answer}");
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct LlmClient {
    provider: Arc<dyn LlmProvider>,
    /// Stamped on every inference span — see [`GenAiContext`].
    genai: Arc<GenAiContext>,
    /// How the provider is sent pictures; `None` when it takes none
    /// (`crate::images`).
    image_wire: Option<ImageWire>,
    /// The call gate every provider request passes, and who this client calls
    /// for (`metering`); `None` sends requests unasked and unrecorded.
    metering: Option<metering::Metering>,
}

impl LlmClient {
    /// Create a client backed by [`AnthropicProvider`] with the default model.
    pub fn new(api_key: impl Into<String>) -> Self {
        Self::with_provider(AnthropicProvider::new(api_key, DEFAULT_MODEL))
    }

    /// Create a client backed by [`AnthropicProvider`] with a custom model.
    pub fn with_model(api_key: impl Into<String>, model: impl Into<String>) -> Self {
        Self::with_provider(AnthropicProvider::new(api_key, model))
    }

    /// Create a client backed by [`OpenAiCompatProvider`] (Chat Completions API).
    ///
    /// Use this for Ollama, vLLM, LM Studio, and any other OpenAI-compatible
    /// backend.  `base_url` should be the API root, e.g.
    /// `"http://localhost:11434/v1"`.
    pub fn with_openai_compat(
        api_key: impl Into<String>,
        model: impl Into<String>,
        base_url: impl Into<String>,
    ) -> Self {
        Self::with_provider(OpenAiCompatProvider::new(api_key, model, base_url))
    }

    /// Create a client backed by a fully custom provider.
    pub fn with_provider(provider: impl LlmProvider + 'static) -> Self {
        Self {
            image_wire: ImageWire::of(&provider),
            provider: Arc::new(provider),
            genai: Arc::new(GenAiContext::default()),
            metering: None,
        }
    }

    /// Attach who is asking, so every inference span carries the tenant,
    /// conversation and agent for per-tenant accounting in the platform
    /// trace store. Absent fields are simply not recorded.
    pub fn with_genai_context(mut self, ctx: GenAiContext) -> Self {
        self.genai = Arc::new(ctx);
        self
    }

    /// The context stamped on inference spans.
    pub fn genai_context(&self) -> &GenAiContext {
        &self.genai
    }

    /// The provider behind this client, for [`crate::engine::LlmEngine`],
    /// which renders messages and spans through it.
    pub(crate) fn provider(&self) -> &dyn LlmProvider {
        &*self.provider
    }

    /// Open the provider stream inside `span`, recording a request-level
    /// failure on it, and hand back the stream wrapped so the span also
    /// learns the response (usage, finish reason, error class).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn observed_stream(
        &self,
        span: &tracing::Span,
        system: &str,
        system_date_suffix: &str,
        messages: &[Value],
        tools: &[agentic_core::tools::ToolDef],
        thinking: &ThinkingConfig,
        response_schema: Option<&super::ResponseSchema>,
        max_tokens_override: Option<u32>,
    ) -> Result<genai::ChunkStream, LlmError> {
        // Every caller already runs inside `span`; this only opens and wraps.
        // The clock starts here, before the request leaves, so time to first
        // chunk includes connect, upload and the provider's queue.
        let started = std::time::Instant::now();
        let stream = self
            .gated(self.provider.stream(
                system,
                system_date_suffix,
                messages,
                tools,
                thinking,
                response_schema,
                max_tokens_override,
            ))
            .await
            .inspect_err(|e| genai::record_error(span, e))?;
        let redact = self.genai.redact.clone();
        Ok(genai::observe(span.clone(), started, stream, redact))
    }

    /// [`Self::observed_stream`] over
    /// [`LlmProvider::stream_without_tool_calls`]: the model sees `r.tools`
    /// but may not call one.
    pub(crate) async fn observed_stream_without_tool_calls(
        &self,
        span: &tracing::Span,
        r: super::StreamRequest<'_>,
    ) -> Result<genai::ChunkStream, LlmError> {
        let started = std::time::Instant::now();
        let stream = (self.gated(self.provider.stream_without_tool_calls(r)).await)
            .inspect_err(|e| genai::record_error(span, e))?;
        let redact = self.genai.redact.clone();
        Ok(genai::observe(span.clone(), started, stream, redact))
    }

    /// Send a single-turn completion and return the assistant's text response.
    pub async fn complete(&self, system: &str, user: &str) -> Result<String, LlmError> {
        let (text, _) = self.complete_with_usage(system, user).await?;
        Ok(text)
    }

    /// Like [`Self::complete`] but with an explicit `max_tokens` cap on the response.
    ///
    /// Useful for constrained outputs (e.g. asking the model to reply with a
    /// single letter).
    pub async fn complete_with_max_tokens(
        &self,
        system: &str,
        user: &str,
        max_tokens: u32,
    ) -> Result<String, LlmError> {
        let messages = vec![json!({"role": "user", "content": user})];
        let span = genai::inference_span(
            &*self.provider,
            &self.genai,
            &InferenceRequest {
                system,
                messages: &messages,
                max_tokens: Some(max_tokens),
                tool_count: 0,
                structured_output: false,
                state: None,
                round: None,
            },
        );
        async {
            // One shot: nothing re-sends the message, so it is not cached.
            let s = (self.observed_stream_one_shot(&span, system, &messages[0], Some(max_tokens)))
                .await?;

            let mut text = String::new();
            let mut s = std::pin::pin!(s);
            while let Some(chunk) = {
                use tokio_stream::StreamExt as _;
                s.next().await
            } {
                if let Chunk::Text(t) = chunk? {
                    text.push_str(&t)
                }
            }

            if text.is_empty() {
                let err = LlmError::Parse("no text content in response".into());
                genai::record_error(&span, &err);
                return Err(err);
            }

            Ok(text)
        }
        .instrument(span.clone())
        .await
    }

    /// Like [`complete`] but also returns the [`Usage`] reported by the API.
    ///
    /// [`complete`]: LlmClient::complete
    pub async fn complete_with_usage(
        &self,
        system: &str,
        user: &str,
    ) -> Result<(String, Usage), LlmError> {
        let messages = vec![json!({"role": "user", "content": user})];
        let span = genai::inference_span(
            &*self.provider,
            &self.genai,
            &InferenceRequest {
                system,
                messages: &messages,
                max_tokens: None,
                tool_count: 0,
                structured_output: false,
                state: None,
                round: None,
            },
        );
        async {
            // One shot: nothing re-sends the message, so it is not cached.
            let s = (self.observed_stream_one_shot(&span, system, &messages[0], None)).await?;

            let mut text = String::new();
            let mut usage = Usage::default();

            let mut s = std::pin::pin!(s);
            while let Some(chunk) = {
                use tokio_stream::StreamExt as _;
                s.next().await
            } {
                match chunk? {
                    Chunk::Text(t) => text.push_str(&t),
                    Chunk::Done(u) => usage = u,
                    _ => {}
                }
            }

            if text.is_empty() {
                let err = LlmError::Parse("no text content in response".into());
                genai::record_error(&span, &err);
                return Err(err);
            }

            tracing::info!(
                name: "llm.usage",
                is_visible = true,
                prompt_tokens = usage.input_tokens as i64,
                completion_tokens = usage.output_tokens as i64,
                total_tokens = (usage.input_tokens + usage.output_tokens) as i64,
                model = %self.provider.model_name(),
                stop_reason = %format!("{:?}", usage.stop_reason),
            );

            Ok((text, usage))
        }
        .instrument(span.clone())
        .await
    }
}

mod attachments;
mod images;
pub(crate) mod metering;
pub(crate) mod one_shot;
mod turn;

pub use turn::{TurnAnswer, TurnRequest};
