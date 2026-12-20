use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use futures_core::Stream;
use serde_json::{Value, json};

use super::*;
use tokio::sync::mpsc;

use agentic_core::events::{CoreEvent, Event, EventStream};
use agentic_core::tools::{ToolDef, ToolOutput};

mod anthropic_tool_pairing;
mod ask_user_resume;
mod batched_tool_suspension;
mod limit_suspension;
mod openai_resume;
mod prompt_caching;
mod streaming;
mod structured_output;
mod thinking_retry;

// ── Anthropic message validation helper ───────────────────────────────────

/// Validates Anthropic's constraint: every `tool_use` block in an
/// assistant message must be matched by a `tool_result` with the same
/// `tool_use_id` in the **immediately** following user message.
///
/// Returns `Ok(())` when the messages satisfy the constraint, or a
/// descriptive `Err(String)` on the first violation.
///
/// Checks both directions:
/// 1. Every `tool_use` in an assistant message must have a matching
///    `tool_result` in the immediately following user message.
/// 2. Every `tool_result` in a user message must have a matching
///    `tool_use` in the immediately preceding assistant message.
fn validate_anthropic_messages(messages: &[Value]) -> Result<(), String> {
    for (i, msg) in messages.iter().enumerate() {
        // Forward check: tool_use → tool_result in next message.
        if msg["role"].as_str() == Some("assistant") {
            let content = match msg["content"].as_array() {
                Some(arr) => arr,
                None => continue,
            };
            let tool_use_ids: Vec<&str> = content
                .iter()
                .filter(|b| b["type"].as_str() == Some("tool_use"))
                .filter_map(|b| b["id"].as_str())
                .collect();
            if tool_use_ids.is_empty() {
                continue;
            }
            let next = messages.get(i + 1).ok_or_else(|| {
                format!("messages.{i}: tool_use ids {tool_use_ids:?} with no following message")
            })?;
            if next["role"].as_str() != Some("user") {
                return Err(format!(
                    "messages.{i}: tool_use followed by role={:?}, expected 'user'",
                    next["role"]
                ));
            }
            let next_content = next["content"]
                .as_array()
                .ok_or_else(|| format!("messages.{}: content is not an array", i + 1))?;
            let result_ids: Vec<&str> = next_content
                .iter()
                .filter(|b| b["type"].as_str() == Some("tool_result"))
                .filter_map(|b| b["tool_use_id"].as_str())
                .collect();
            for tid in &tool_use_ids {
                if !result_ids.contains(tid) {
                    return Err(format!(
                        "messages.{i}: tool_use id '{tid}' has no matching tool_result \
                         in messages.{}. tool_use_ids={tool_use_ids:?}, result_ids={result_ids:?}",
                        i + 1
                    ));
                }
            }
        }

        // Reverse check: every tool_result in a user message must have a
        // matching tool_use in the immediately preceding assistant message.
        // This is the constraint the Anthropic API enforces with:
        //   "unexpected `tool_use_id` found in `tool_result` blocks".
        if msg["role"].as_str() == Some("user") {
            let content = match msg["content"].as_array() {
                Some(arr) => arr,
                None => continue,
            };
            let result_ids: Vec<&str> = content
                .iter()
                .filter(|b| b["type"].as_str() == Some("tool_result"))
                .filter_map(|b| b["tool_use_id"].as_str())
                .collect();
            if result_ids.is_empty() {
                continue;
            }
            let prev = if i == 0 {
                return Err(format!(
                    "messages.{i}: tool_result ids {result_ids:?} in first message \
                     (no preceding assistant message with tool_use)"
                ));
            } else {
                &messages[i - 1]
            };
            if prev["role"].as_str() != Some("assistant") {
                return Err(format!(
                    "messages.{i}: tool_result ids {result_ids:?} preceded by \
                     role={:?}, expected 'assistant'",
                    prev["role"]
                ));
            }
            let prev_content = prev["content"]
                .as_array()
                .ok_or_else(|| format!("messages.{}: content is not an array", i - 1))?;
            let use_ids: Vec<&str> = prev_content
                .iter()
                .filter(|b| b["type"].as_str() == Some("tool_use"))
                .filter_map(|b| b["id"].as_str())
                .collect();
            for rid in &result_ids {
                if !use_ids.contains(rid) {
                    return Err(format!(
                        "messages.{i}: tool_result id '{rid}' has no matching tool_use \
                         in messages.{}. result_ids={result_ids:?}, use_ids={use_ids:?}",
                        i - 1
                    ));
                }
            }
        }
    }
    Ok(())
}

// ── AnthropicMockProvider ─────────────────────────────────────────────────

/// A mock [`LlmProvider`] that uses **Anthropic-style** message formatting
/// (matching [`AnthropicProvider`]) and captures the `messages` array sent
/// to each [`stream`] call so tests can validate the conversation structure
/// without a network round-trip.
struct AnthropicMockProvider {
    rounds: Mutex<VecDeque<Vec<Result<Chunk, LlmError>>>>,
    captured: Arc<Mutex<Vec<Vec<Value>>>>,
}

impl AnthropicMockProvider {
    fn new(
        rounds: Vec<Vec<Result<Chunk, LlmError>>>,
        captured: Arc<Mutex<Vec<Vec<Value>>>>,
    ) -> Self {
        Self {
            rounds: Mutex::new(rounds.into()),
            captured,
        }
    }

    /// Identical to [`AnthropicProvider::block_to_wire`].
    fn block_to_wire(block: &ContentBlock) -> Value {
        match block {
            ContentBlock::Thinking { provider_data } => provider_data.clone(),
            ContentBlock::RedactedThinking { provider_data } => provider_data.clone(),
            ContentBlock::ServerTool { provider_data } => provider_data.clone(),
            ContentBlock::Text { text } => json!({"type": "text", "text": text}),
            ContentBlock::ToolUse {
                id, name, input, ..
            } => json!({
                "type": "tool_use",
                "id": id,
                "name": name,
                "input": input
            }),
        }
    }
}

#[async_trait::async_trait]
impl LlmProvider for AnthropicMockProvider {
    async fn stream(
        &self,
        _system: &str,
        _system_date_suffix: &str,
        messages: &[Value],
        _tools: &[ToolDef],
        _thinking: &ThinkingConfig,
        _response_schema: Option<&ResponseSchema>,
        _max_tokens_override: Option<u32>,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<Chunk, LlmError>> + Send>>, LlmError> {
        self.captured.lock().unwrap().push(messages.to_vec());
        let chunks = self.rounds.lock().unwrap().pop_front().unwrap_or_default();
        Ok(Box::pin(tokio_stream::iter(chunks)))
    }

    /// Anthropic-style: all blocks serialised into one assistant message.
    fn assistant_message(&self, blocks: &[ContentBlock]) -> Value {
        let content: Vec<Value> = blocks.iter().map(Self::block_to_wire).collect();
        json!({"role": "assistant", "content": content})
    }

    /// Anthropic-style: all results batched into a single user message.
    fn tool_result_messages(&self, results: &[(String, String, bool)]) -> Vec<Value> {
        let result_blocks: Vec<Value> = results
            .iter()
            .map(|(id, content, is_error)| {
                json!({
                    "type": "tool_result",
                    "tool_use_id": id,
                    "content": content,
                    "is_error": is_error
                })
            })
            .collect();
        vec![json!({"role": "user", "content": result_blocks})]
    }

    fn model_name(&self) -> &str {
        "mock-anthropic"
    }
}

// ── MockProvider ──────────────────────────────────────────────────────────

/// A mock [`LlmProvider`] that returns pre-defined [`Chunk`] sequences.
///
/// Each call to [`stream`] pops one `Vec<Chunk>` from the front of the
/// queue.  If the queue is empty, returns an empty stream.
struct MockProvider {
    rounds: Mutex<VecDeque<Vec<Result<Chunk, LlmError>>>>,
}

impl MockProvider {
    fn new(rounds: Vec<Vec<Result<Chunk, LlmError>>>) -> Self {
        Self {
            rounds: Mutex::new(rounds.into()),
        }
    }
}

#[async_trait::async_trait]
impl LlmProvider for MockProvider {
    async fn stream(
        &self,
        _system: &str,
        _system_date_suffix: &str,
        _messages: &[Value],
        _tools: &[ToolDef],
        _thinking: &ThinkingConfig,
        _response_schema: Option<&ResponseSchema>,
        _max_tokens_override: Option<u32>,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<Chunk, LlmError>> + Send>>, LlmError> {
        let chunks = self.rounds.lock().unwrap().pop_front().unwrap_or_default();
        Ok(Box::pin(tokio_stream::iter(chunks)))
    }

    fn assistant_message(&self, _blocks: &[ContentBlock]) -> Value {
        json!({"role": "assistant", "content": []})
    }

    fn tool_result_messages(&self, results: &[(String, String, bool)]) -> Vec<Value> {
        results
            .iter()
            .map(|(id, content, _)| {
                json!({
                    "role": "tool",
                    "tool_call_id": id,
                    "content": content
                })
            })
            .collect()
    }

    fn model_name(&self) -> &str {
        "mock-openai"
    }
}

// Helper: collect events from channel after closing sender.
async fn drain_events(mut rx: mpsc::Receiver<Event<()>>) -> Vec<String> {
    let mut tags = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        if let Event::Core(core) = ev {
            let tag = match core {
                CoreEvent::LlmStart { .. } => "LlmStart",
                CoreEvent::LlmToken { .. } => "LlmToken",
                CoreEvent::LlmEnd { .. } => "LlmEnd",
                CoreEvent::ThinkingStart { .. } => "ThinkingStart",
                CoreEvent::ThinkingToken { .. } => "ThinkingToken",
                CoreEvent::ThinkingEnd { .. } => "ThinkingEnd",
                CoreEvent::ToolCall { .. } => "ToolCall",
                CoreEvent::ToolResult { .. } => "ToolResult",
                _ => "Other",
            };
            tags.push(tag.to_string());
        }
    }
    tags
}

// ── OpenAI Responses API mock provider ────────────────────────────────────

/// Mock provider that serialises messages in the **OpenAI Responses API**
/// format (flat items with `type: "function_call"` / `"function_call_output"`).
/// Used to test that `build_resume_messages` and `find_suspended_tool_id` correctly
/// handle the Responses API message shape.
struct OpenAiMockProvider {
    rounds: Mutex<VecDeque<Vec<Result<Chunk, LlmError>>>>,
    captured: Arc<Mutex<Vec<Vec<Value>>>>,
}

impl OpenAiMockProvider {
    fn new(
        rounds: Vec<Vec<Result<Chunk, LlmError>>>,
        captured: Arc<Mutex<Vec<Vec<Value>>>>,
    ) -> Self {
        Self {
            rounds: Mutex::new(rounds.into()),
            captured,
        }
    }
}

#[async_trait::async_trait]
impl LlmProvider for OpenAiMockProvider {
    async fn stream(
        &self,
        _system: &str,
        _system_date_suffix: &str,
        messages: &[Value],
        _tools: &[ToolDef],
        _thinking: &ThinkingConfig,
        _response_schema: Option<&ResponseSchema>,
        _max_tokens_override: Option<u32>,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<Chunk, LlmError>> + Send>>, LlmError> {
        self.captured.lock().unwrap().push(messages.to_vec());
        let chunks = self.rounds.lock().unwrap().pop_front().unwrap_or_default();
        Ok(Box::pin(tokio_stream::iter(chunks)))
    }

    /// OpenAI Responses API style: returns Value::Array of individual items.
    fn assistant_message(&self, blocks: &[ContentBlock]) -> Value {
        let mut items: Vec<Value> = Vec::new();
        let mut text_parts: Vec<Value> = Vec::new();

        let flush_text = |parts: &mut Vec<Value>, out: &mut Vec<Value>| {
            if !parts.is_empty() {
                out.push(json!({
                    "type": "message",
                    "role": "assistant",
                    "content": parts.drain(..).collect::<Vec<_>>()
                }));
            }
        };

        for block in blocks {
            match block {
                ContentBlock::ServerTool { .. } => {}
                ContentBlock::Text { text } => {
                    text_parts.push(json!({"type": "output_text", "text": text}));
                }
                ContentBlock::ToolUse {
                    id, name, input, ..
                } => {
                    flush_text(&mut text_parts, &mut items);
                    items.push(json!({
                        "type": "function_call",
                        "call_id": id,
                        "name": name,
                        "arguments": input.to_string()
                    }));
                }
                ContentBlock::Thinking { provider_data }
                | ContentBlock::RedactedThinking { provider_data } => {
                    flush_text(&mut text_parts, &mut items);
                    items.push(provider_data.clone());
                }
            }
        }
        flush_text(&mut text_parts, &mut items);
        Value::Array(items)
    }

    /// OpenAI Responses API style: one `function_call_output` per result.
    fn tool_result_messages(&self, results: &[(String, String, bool)]) -> Vec<Value> {
        results
            .iter()
            .map(|(call_id, content, _is_error)| {
                json!({
                    "type": "function_call_output",
                    "call_id": call_id,
                    "output": content
                })
            })
            .collect()
    }

    fn model_name(&self) -> &str {
        "mock-openai-responses"
    }
}

/// Validates OpenAI Responses API constraint: every `function_call` item
/// must be followed (eventually) by a `function_call_output` with the same
/// `call_id`.  Items may be nested inside arrays (assistant turns).
fn validate_openai_messages(messages: &[Value]) -> Result<(), String> {
    // Flatten: arrays become individual items, objects stay as-is.
    let flat: Vec<&Value> = messages
        .iter()
        .flat_map(|m| {
            if let Some(arr) = m.as_array() {
                arr.iter().collect::<Vec<_>>()
            } else {
                vec![m]
            }
        })
        .collect();

    let call_ids: Vec<&str> = flat
        .iter()
        .filter(|v| v["type"].as_str() == Some("function_call"))
        .filter_map(|v| v["call_id"].as_str())
        .collect();

    let output_ids: Vec<&str> = flat
        .iter()
        .filter(|v| v["type"].as_str() == Some("function_call_output"))
        .filter_map(|v| v["call_id"].as_str())
        .collect();

    for cid in &call_ids {
        if !output_ids.contains(cid) {
            return Err(format!(
                "No tool output found for function call {cid}. \
                 call_ids={call_ids:?}, output_ids={output_ids:?}"
            ));
        }
    }
    Ok(())
}
