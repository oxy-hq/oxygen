//! What `LlmEngine` sends back across the turns of a run, through the real
//! providers' message shapes: each API refuses a request whose history breaks
//! its rules, so a run would die on its second turn.

use std::pin::Pin;
use std::sync::{Arc, Mutex};

use agentic_core::react::{Decision, Entry, Transcript, Turn};
use agentic_core::tools::ToolDef;
use futures_core::Stream;
use serde_json::{Value, json};

use super::mock::{MockProvider, Round, Seen};
use super::tests::{decide, done, question, text};
use super::{EngineConfig, LlmEngine};
use crate::{
    AnthropicProvider, Chunk, ContentBlock, LlmClient, LlmError, LlmProvider, OpenAiProvider,
    ResponseSchema, StopReason, ThinkingConfig, ToolCallChunk, Usage,
};

// ── Helpers ───────────────────────────────────────────────────────────────

/// A scripted stream with the message shapes of the real provider `P`.
struct Wire<P> {
    script: MockProvider,
    shapes: P,
}

#[async_trait::async_trait]
impl<P: LlmProvider> LlmProvider for Wire<P> {
    async fn stream(
        &self,
        system: &str,
        system_date_suffix: &str,
        messages: &[Value],
        tools: &[ToolDef],
        thinking: &ThinkingConfig,
        response_schema: Option<&ResponseSchema>,
        max_tokens_override: Option<u32>,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<Chunk, LlmError>> + Send>>, LlmError> {
        // bca: suppress(nargs) -- the LlmProvider trait fixes this signature
        (self.script.stream(
            system,
            system_date_suffix,
            messages,
            tools,
            thinking,
            response_schema,
            max_tokens_override,
        ))
        .await
    }

    fn assistant_message(&self, blocks: &[ContentBlock]) -> Value {
        self.shapes.assistant_message(blocks)
    }

    fn tool_result_messages(&self, results: &[(String, String, bool)]) -> Vec<Value> {
        self.shapes.tool_result_messages(results)
    }

    fn model_name(&self) -> &str {
        self.shapes.model_name()
    }
}

fn engine_over<P: LlmProvider + 'static>(
    shapes: P,
    rounds: Vec<Round>,
) -> (LlmEngine, Arc<Mutex<Seen>>) {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let script = MockProvider {
        rounds: Mutex::new(rounds.into()),
        seen: seen.clone(),
    };
    let client = LlmClient::with_provider(Wire { script, shapes });
    (LlmEngine::new(client, EngineConfig::default()), seen)
}

/// Runs turns until the model replies, answering every tool call, as the react
/// loop does. Returns the messages of the last request.
async fn run_to_reply(e: &LlmEngine, seen: &Mutex<Seen>) -> Vec<Value> {
    let mut t = question("q");
    loop {
        match decide(e, &t).await.0.expect("a turn") {
            Decision::Reply(_) => break,
            Decision::CallTools(turn) => answer_calls(&mut t, turn),
        }
    }
    seen.lock().unwrap().messages.last().unwrap().clone()
}

fn answer_calls(t: &mut Transcript, turn: Turn) {
    let ids: Vec<String> = turn.tool_calls.iter().map(|c| c.id.clone()).collect();
    t.entries.push(Entry::Assistant(turn));
    for id in ids {
        t.entries.push(Entry::ToolResult {
            text: format!("out {id}"),
            call_id: id,
            is_error: false,
        });
    }
}

fn call(id: &str, provider_data: Option<Value>) -> Result<Chunk, LlmError> {
    Ok(Chunk::ToolCall(ToolCallChunk {
        id: id.into(),
        name: "query".into(),
        input: json!({"sql": id}),
        provider_data,
    }))
}

fn thinking(provider_data: Value) -> Result<Chunk, LlmError> {
    Ok(Chunk::RawBlock(ContentBlock::Thinking { provider_data }))
}

fn reply_round() -> Round {
    Round::Chunks(vec![text("done"), done(StopReason::EndTurn)])
}

/// The ids of `message`'s content blocks of `kind`, read from `key`.
fn block_ids<'a>(message: &'a Value, kind: &str, key: &str) -> Vec<&'a str> {
    let blocks = message["content"].as_array().expect("content blocks");
    (blocks.iter().filter(|b| b["type"] == kind))
        .filter_map(|b| b[key].as_str())
        .collect()
}

/// Every item of an OpenAI Responses history, assistant turns flattened, named
/// by its type and the id that pairs it.
fn openai_items(messages: &[Value]) -> Vec<String> {
    let flat = messages.iter().flat_map(|m| match m.as_array() {
        Some(items) => items.iter().collect::<Vec<_>>(),
        None => vec![m],
    });
    flat.map(|i| {
        let kind = i["type"].as_str().or(i["role"].as_str()).unwrap_or("?");
        let id = i["call_id"].as_str().or(i["id"].as_str()).unwrap_or("");
        format!("{kind} {id}").trim().to_string()
    })
    .collect()
}

// ── Tests ─────────────────────────────────────────────────────────────────

/// "`tool_use` ids were found without `tool_result` blocks immediately
/// after": every call of a batch is answered in the one user message that
/// follows it, on every turn, with text before the calls.
#[tokio::test]
async fn anthropic_gets_every_result_of_a_batch_in_the_next_message() {
    let rounds = vec![
        Round::Chunks(vec![
            text("looking"),
            call("a", None),
            call("b", None),
            done(StopReason::ToolUse),
        ]),
        Round::Chunks(vec![call("c", None), done(StopReason::ToolUse)]),
        reply_round(),
    ];
    let (e, seen) = engine_over(AnthropicProvider::new("k", "claude-sonnet-4-6"), rounds);
    let sent = run_to_reply(&e, &seen).await;

    let roles: Vec<&str> = sent.iter().filter_map(|m| m["role"].as_str()).collect();
    assert_eq!(roles, ["user", "assistant", "user", "assistant", "user"]);
    assert_eq!(sent[1]["content"][0]["text"], "looking");
    assert_eq!(block_ids(&sent[1], "tool_use", "id"), ["a", "b"]);
    assert_eq!(
        block_ids(&sent[2], "tool_result", "tool_use_id"),
        ["a", "b"]
    );
    assert_eq!(block_ids(&sent[3], "tool_use", "id"), ["c"]);
    assert_eq!(block_ids(&sent[4], "tool_result", "tool_use_id"), ["c"]);
}

/// A thinking block goes back whole, its signature included, on every later
/// request of the run: the API rejects an altered one.
#[tokio::test]
async fn anthropic_gets_its_thinking_blocks_back_verbatim() {
    let block = json!({"type": "thinking", "thinking": "hmm", "signature": "sig=="});
    let redacted = json!({"type": "redacted_thinking", "data": "opaque"});
    let rounds = vec![
        Round::Chunks(vec![
            thinking(block.clone()),
            Ok(Chunk::RawBlock(ContentBlock::RedactedThinking {
                provider_data: redacted.clone(),
            })),
            call("a", None),
            done(StopReason::ToolUse),
        ]),
        Round::Chunks(vec![call("b", None), done(StopReason::ToolUse)]),
        reply_round(),
    ];
    let (e, seen) = engine_over(AnthropicProvider::new("k", "claude-sonnet-4-6"), rounds);
    let sent = run_to_reply(&e, &seen).await;
    assert_eq!(sent[1]["content"][0], block);
    assert_eq!(sent[1]["content"][1], redacted);
    assert_eq!(sent[1]["content"][2]["type"], "tool_use");
}

/// "Item of type 'reasoning' was provided without its required following
/// item": each reasoning item stays directly ahead of its own call, and "No
/// tool output found for function call": each call has its output.
#[tokio::test]
async fn openai_gets_each_reasoning_item_ahead_of_its_own_call() {
    let reasoning = |id: &str| thinking(json!({"type": "reasoning", "id": id}));
    let native = |id: &str| {
        let item = json!({
            "type": "function_call", "id": format!("fc_{id}"), "call_id": id,
            "name": "query", "arguments": "{}", "status": "completed"
        });
        call(id, Some(item))
    };
    let rounds = vec![
        Round::Chunks(vec![
            reasoning("r1"),
            native("a"),
            reasoning("r2"),
            native("b"),
            done(StopReason::ToolUse),
        ]),
        reply_round(),
    ];
    let (e, seen) = engine_over(OpenAiProvider::new("k", "gpt-5.4"), rounds);
    let sent = run_to_reply(&e, &seen).await;
    assert_eq!(
        openai_items(&sent),
        [
            "user",
            "reasoning r1",
            "function_call a",
            "reasoning r2",
            "function_call b",
            "function_call_output a",
            "function_call_output b",
        ]
    );
    // The native item goes back whole: the API wants its `id` and `status`.
    let first_call = &sent[1][1];
    assert_eq!(first_call["id"], "fc_a");
    assert_eq!(first_call["status"], "completed");
}

/// A UI closes a thinking block on `thinking_end`, so every start has one: when
/// thinking gives way to text, twice in one stream, and when the stream breaks.
#[tokio::test]
async fn every_thinking_start_is_closed() {
    let think = |t: &str| Ok(Chunk::ThinkingSummary(t.into()));
    let interleaved = vec![Round::Chunks(vec![
        think("one"),
        text("a"),
        think("two"),
        text("b"),
        done(StopReason::EndTurn),
    ])];
    let provider = || AnthropicProvider::new("k", "claude-sonnet-4-6");
    let (e, _) = engine_over(provider(), interleaved);
    let (out, events) = decide(&e, &question("q")).await;
    out.expect("a reply");
    let block = [
        "thinking_start",
        "thinking_token",
        "thinking_end",
        "llm_token",
    ];
    assert_eq!(events[0], "llm_start");
    assert_eq!(events[1..5], block);
    assert_eq!(events[5..], block);

    let broken = Round::Chunks(vec![think("one"), Err(LlmError::Auth("gone".into()))]);
    let (e, _) = engine_over(provider(), vec![broken]);
    let (out, events) = decide(&e, &question("q")).await;
    assert!(out.is_err(), "{out:?}");
    assert_eq!(events.last().map(String::as_str), Some("thinking_end"));
}

/// The cache counts reach the turn the driver writes on `llm_end`.
#[tokio::test]
async fn cache_tokens_reach_the_turns_usage() {
    let usage = Usage {
        input_tokens: 10,
        output_tokens: 20,
        cache_creation_input_tokens: 1234,
        cache_read_input_tokens: 5678,
        ..Default::default()
    };
    let round = Round::Chunks(vec![text("hi"), Ok(Chunk::Done(usage))]);
    let provider = AnthropicProvider::new("k", "claude-sonnet-4-6");
    let (e, _) = engine_over(provider, vec![round]);
    let Ok(Decision::Reply(turn)) = decide(&e, &question("q")).await.0 else {
        panic!("expected a reply");
    };
    assert_eq!(turn.usage.cache_write_tokens, 1234);
    assert_eq!(turn.usage.cache_read_tokens, 5678);
}
