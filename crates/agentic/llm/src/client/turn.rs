//! [`LlmClient::single_turn`]: one provider round over a history the caller
//! holds, with tools the caller runs itself. No tool loop: the tool calls
//! come back as the model made them.
//!
//! For a surface that forwards one turn (the world-model voice proxy) and
//! must not build a provider of its own, so its call gets an inference span
//! and passes the call gate like any other.

use serde_json::Value;
use tracing::Instrument as _;

use agentic_core::tools::ToolDef;

use super::LlmClient;
use crate::genai::{self, InferenceRequest};
use crate::{Chunk, LlmError, ThinkingConfig, ToolCallChunk, Usage};

/// One turn to run.
pub struct TurnRequest<'a> {
    pub system: &'a str,
    /// Provider-native message turns, sent as they are.
    pub messages: &'a [Value],
    pub tools: &'a [ToolDef],
    pub max_tokens: Option<u32>,
}

/// What the model answered: its text, the tool calls it made, and the usage
/// the provider reported (`None` when it reported none).
#[derive(Debug, Default)]
pub struct TurnAnswer {
    pub text: String,
    pub tool_calls: Vec<ToolCallChunk>,
    pub usage: Option<Usage>,
}

impl LlmClient {
    /// Send `request` once and return what came back. An answer with no text
    /// is not an error: a turn may be tool calls only.
    pub async fn single_turn(&self, request: &TurnRequest<'_>) -> Result<TurnAnswer, LlmError> {
        let span = genai::inference_span(
            &*self.provider,
            &self.genai,
            &InferenceRequest {
                system: request.system,
                messages: request.messages,
                max_tokens: request.max_tokens,
                tool_count: request.tools.len(),
                structured_output: false,
                state: None,
                round: None,
            },
        );
        async {
            let stream = self
                .observed_stream(
                    &span,
                    request.system,
                    "",
                    request.messages,
                    request.tools,
                    &ThinkingConfig::Disabled,
                    None,
                    request.max_tokens,
                )
                .await?;
            let mut answer = TurnAnswer::default();
            let mut stream = std::pin::pin!(stream);
            while let Some(chunk) = {
                use tokio_stream::StreamExt as _;
                stream.next().await
            } {
                match chunk? {
                    Chunk::Text(text) => answer.text.push_str(&text),
                    Chunk::ToolCall(call) => answer.tool_calls.push(call),
                    Chunk::Done(usage) => answer.usage = Some(usage),
                    Chunk::ThinkingSummary(_) | Chunk::RawBlock(_) => {}
                }
            }
            Ok(answer)
        }
        .instrument(span.clone())
        .await
    }
}
