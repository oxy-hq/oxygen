use super::*;

// ── Anthropic prompt-caching wire format ──────────────────────────────────

/// `build_request_body` must mark the system content block with
/// `cache_control: ephemeral` so Anthropic caches the system prefix.
#[test]
fn build_request_body_marks_system_with_cache_control() {
    let provider = super::super::anthropic::AnthropicProvider::new("k", "claude-sonnet-4-6");
    let body = provider.build_request_body(
        "you are an assistant",
        "",
        &[],
        &[],
        &super::super::ThinkingConfig::Disabled,
        None,
        None,
    );
    let system = body["system"]
        .as_array()
        .expect("system field is a content-blocks array");
    assert_eq!(
        system.len(),
        1,
        "expected one system block when no date hint"
    );
    assert_eq!(system[0]["type"].as_str(), Some("text"));
    assert_eq!(system[0]["text"].as_str(), Some("you are an assistant"));
    assert_eq!(
        system[0]["cache_control"],
        json!({"type": "ephemeral"}),
        "system block must carry cache_control"
    );
}

/// When `system_date_suffix` is non-empty, the system field must contain
/// two blocks: the first cached, the second uncached.  This lets the
/// time-varying date string sit *after* the cache breakpoint.
#[test]
fn build_request_body_emits_two_system_blocks_when_date_suffix_set() {
    let provider = super::super::anthropic::AnthropicProvider::new("k", "claude-sonnet-4-6");
    let body = provider.build_request_body(
        "static instructions",
        "Today is 2026-04-25.",
        &[],
        &[],
        &super::super::ThinkingConfig::Disabled,
        None,
        None,
    );
    let system = body["system"].as_array().expect("system is array");
    assert_eq!(system.len(), 2, "expected static + date suffix blocks");
    assert_eq!(
        system[0]["text"].as_str(),
        Some("static instructions"),
        "first block is the static prefix"
    );
    assert_eq!(
        system[0]["cache_control"],
        json!({"type": "ephemeral"}),
        "static prefix must carry cache_control"
    );
    assert_eq!(
        system[1]["text"].as_str(),
        Some("Today is 2026-04-25."),
        "second block is the dynamic date suffix"
    );
    assert!(
        system[1].get("cache_control").is_none(),
        "date suffix must NOT carry cache_control — it would invalidate the prefix daily"
    );
}

/// Only the LAST tool gets `cache_control`.  Setting it on every tool
/// would consume one of Anthropic's four breakpoint slots per tool.
#[test]
fn build_request_body_marks_only_last_tool() {
    use agentic_core::tools::ToolDef;
    let tools = vec![
        ToolDef {
            name: "first".into(),
            description: "first tool".into(),
            parameters: json!({"type": "object", "properties": {}}),
            strict: false,
        },
        ToolDef {
            name: "second".into(),
            description: "second tool".into(),
            parameters: json!({"type": "object", "properties": {}}),
            strict: false,
        },
    ];
    let provider = super::super::anthropic::AnthropicProvider::new("k", "claude-sonnet-4-6");
    let body = provider.build_request_body(
        "system",
        "",
        &[],
        &tools,
        &super::super::ThinkingConfig::Disabled,
        None,
        None,
    );
    let tools_arr = body["tools"].as_array().expect("tools array present");
    assert_eq!(tools_arr.len(), 2);
    assert!(
        tools_arr[0].get("cache_control").is_none(),
        "first tool must NOT carry cache_control"
    );
    assert_eq!(
        tools_arr[1]["cache_control"],
        json!({"type": "ephemeral"}),
        "last tool must carry cache_control"
    );
}

/// When the system prompt is empty, no system block is emitted (and so no
/// orphan `cache_control` slot is consumed).
#[test]
fn build_request_body_omits_system_block_when_empty_system() {
    let provider = super::super::anthropic::AnthropicProvider::new("k", "claude-sonnet-4-6");
    let body = provider.build_request_body(
        "",
        "",
        &[],
        &[],
        &super::super::ThinkingConfig::Disabled,
        None,
        None,
    );
    let system = body["system"].as_array().expect("system is array");
    assert!(system.is_empty(), "no system block when prompt is empty");
}

/// Edge case: empty static system but a non-empty date suffix.  The single
/// emitted block is the date hint and must NOT carry `cache_control` — a
/// daily-rotating cache breakpoint would burn one of Anthropic's four slots
/// for nothing.
#[test]
fn build_request_body_emits_only_uncached_date_block_when_static_empty() {
    let provider = super::super::anthropic::AnthropicProvider::new("k", "claude-sonnet-4-6");
    let body = provider.build_request_body(
        "",
        "Today is 2026-04-25.",
        &[],
        &[],
        &super::super::ThinkingConfig::Disabled,
        None,
        None,
    );
    let system = body["system"].as_array().expect("system is array");
    assert_eq!(system.len(), 1, "expected just the date suffix block");
    assert_eq!(system[0]["text"].as_str(), Some("Today is 2026-04-25."));
    assert!(
        system[0].get("cache_control").is_none(),
        "date-only block must not carry cache_control"
    );
}

/// `Usage` cache fields must round-trip through `CoreEvent::LlmEnd` so
/// callers (frontend, tracing, DB) can compute hit ratios.  Uses the
/// existing mock-provider plumbing instead of a real HTTP server.
#[tokio::test]
async fn cache_tokens_propagate_from_provider_to_llm_end_event() {
    let provider = MockProvider::new(vec![vec![
        Ok(Chunk::Text(String::new())),
        Ok(Chunk::Text("hello".into())),
        Ok(Chunk::Done(Usage {
            input_tokens: 100,
            output_tokens: 20,
            cache_creation_input_tokens: 1234,
            cache_read_input_tokens: 5678,
            stop_reason: StopReason::EndTurn,
            advisor: Default::default(),
        })),
    ]]);
    let client = LlmClient::with_provider(provider);

    let (tx, rx) = mpsc::channel::<Event<()>>(64);
    let events: Option<EventStream<()>> = Some(tx);

    let _ = client
        .run_with_tools::<(), _>(
            "system prompt",
            "hi",
            &[],
            |_, _| Box::pin(async { Ok(Box::new(Value::Null) as Box<dyn ToolOutput>) }),
            &events,
            ToolLoopConfig {
                max_tool_rounds: 1,
                state: "test".into(),
                ..Default::default()
            },
        )
        .await
        .expect("run_with_tools should succeed");
    drop(events);

    let mut creation_seen = 0usize;
    let mut read_seen = 0usize;
    let mut llm_end_seen = false;
    let mut rx = rx;
    while let Some(ev) = rx.recv().await {
        if let Event::Core(CoreEvent::LlmEnd {
            cache_creation_input_tokens,
            cache_read_input_tokens,
            output_tokens,
            ..
        }) = ev
        {
            creation_seen = cache_creation_input_tokens;
            read_seen = cache_read_input_tokens;
            assert_eq!(output_tokens, 20);
            llm_end_seen = true;
        }
    }
    assert!(llm_end_seen, "expected at least one LlmEnd event");
    assert_eq!(creation_seen, 1234);
    assert_eq!(read_seen, 5678);
}

// ── Per-round message-level cache breakpoint ──────────────────────────────

/// `build_request_body` must mark the last content block of the last
/// message so Round N reads the growing tool_use / tool_result history
/// from cache instead of re-paying for it every round.
#[test]
fn build_request_body_marks_last_message_block_with_cache_control() {
    let messages = vec![json!({
        "role": "user",
        "content": [
            {"type": "tool_result", "tool_use_id": "t1", "content": "row 1"},
            {"type": "tool_result", "tool_use_id": "t2", "content": "row 2"},
        ]
    })];
    let provider = super::super::anthropic::AnthropicProvider::new("k", "claude-sonnet-4-6");
    let body = provider.build_request_body(
        "system",
        "",
        &messages,
        &[],
        &super::super::ThinkingConfig::Disabled,
        None,
        None,
    );
    let blocks = body["messages"][0]["content"]
        .as_array()
        .expect("content remains an array");
    assert!(
        blocks[0].get("cache_control").is_none(),
        "non-last block must NOT carry cache_control"
    );
    assert_eq!(
        blocks[1]["cache_control"],
        json!({"type": "ephemeral"}),
        "last block must carry cache_control"
    );
}

/// String-valued `content` (e.g. the initial user question) must be
/// lifted to a one-element block array so the cache marker can attach.
#[test]
fn build_request_body_lifts_string_content_to_blocks_for_caching() {
    let messages = vec![json!({"role": "user", "content": "what is 2+2?"})];
    let provider = super::super::anthropic::AnthropicProvider::new("k", "claude-sonnet-4-6");
    let body = provider.build_request_body(
        "system",
        "",
        &messages,
        &[],
        &super::super::ThinkingConfig::Disabled,
        None,
        None,
    );
    let content = body["messages"][0]["content"]
        .as_array()
        .expect("string content was lifted to an array");
    assert_eq!(content.len(), 1);
    assert_eq!(content[0]["type"].as_str(), Some("text"));
    assert_eq!(content[0]["text"].as_str(), Some("what is 2+2?"));
    assert_eq!(content[0]["cache_control"], json!({"type": "ephemeral"}));
}

/// Critical guarantee: ONLY the last message gets a cache breakpoint.
/// Marking earlier messages would silently exhaust Anthropic's 4-slot
/// budget — already two slots are taken by system + last tool, leaving
/// just one for the message tail.
#[test]
fn build_request_body_marks_only_last_message_not_earlier_ones() {
    let messages = vec![
        json!({"role": "user", "content": "initial question"}),
        json!({
            "role": "assistant",
            "content": [{"type": "tool_use", "id": "t1", "name": "fn", "input": {}}]
        }),
        json!({
            "role": "user",
            "content": [{"type": "tool_result", "tool_use_id": "t1", "content": "row"}]
        }),
    ];
    let provider = super::super::anthropic::AnthropicProvider::new("k", "claude-sonnet-4-6");
    let body = provider.build_request_body(
        "sys",
        "",
        &messages,
        &[],
        &super::super::ThinkingConfig::Disabled,
        None,
        None,
    );
    // First message kept its string form (or, if lifted, would not carry
    // cache_control on the lifted block).  Either way: no breakpoint.
    let m0_content = &body["messages"][0]["content"];
    if let Some(arr) = m0_content.as_array() {
        for block in arr {
            assert!(
                block.get("cache_control").is_none(),
                "msg[0] block must NOT carry cache_control: {block}"
            );
        }
    } else {
        assert!(
            m0_content.is_string(),
            "msg[0] should still be a plain string"
        );
    }
    // Second message's tool_use block must NOT be marked.
    let m1_block0 = &body["messages"][1]["content"][0];
    assert!(
        m1_block0.get("cache_control").is_none(),
        "msg[1] block must NOT carry cache_control"
    );
    // Only the last message's last block should be marked.
    let last_block = &body["messages"][2]["content"][0];
    assert_eq!(
        last_block["cache_control"],
        json!({"type": "ephemeral"}),
        "only the last message's last block must carry cache_control"
    );
}

/// `cache_control` on a thinking block is rejected by the API, so the
/// marker must skip over thinking entries and attach to the nearest
/// non-thinking block (or no-op if none exists).
#[test]
fn build_request_body_skips_thinking_block_when_marking_last_message() {
    // Hypothetical malformed-but-tolerated history: assistant turn ending
    // in a thinking block.  The marker must skip the thinking and land on
    // the text block before it.
    let messages = vec![json!({
        "role": "assistant",
        "content": [
            {"type": "text", "text": "let me think"},
            {"type": "thinking", "thinking": "...", "signature": "sig"},
        ]
    })];
    let provider = super::super::anthropic::AnthropicProvider::new("k", "claude-sonnet-4-6");
    let body = provider.build_request_body(
        "system",
        "",
        &messages,
        &[],
        &super::super::ThinkingConfig::Disabled,
        None,
        None,
    );
    let blocks = body["messages"][0]["content"].as_array().unwrap();
    assert!(
        blocks[1].get("cache_control").is_none(),
        "thinking block must NEVER carry cache_control"
    );
    assert_eq!(
        blocks[0]["cache_control"],
        json!({"type": "ephemeral"}),
        "marker falls back to the preceding non-thinking block"
    );
}

// ── One-shot helpers: the system prompt is cached, the message is not ─────

/// The Messages API's stream for the answer "ok".
const ANTHROPIC_OK_SSE: &str = concat!(
    "event: message_start\n",
    "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":9}}}\n\n",
    "event: content_block_start\n",
    "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
    "event: content_block_delta\n",
    "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"ok\"}}\n\n",
    "event: content_block_stop\n",
    "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
    "event: message_delta\n",
    "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":1}}\n\n",
    "event: message_stop\n",
    "data: {\"type\":\"message_stop\"}\n\n",
);

/// A client over Anthropic at a fake answering every request with "ok".
async fn anthropic_fake() -> (wiremock::MockServer, LlmClient) {
    use wiremock::matchers::{method, path};
    let server = wiremock::MockServer::start().await;
    let ok =
        wiremock::ResponseTemplate::new(200).set_body_raw(ANTHROPIC_OK_SSE, "text/event-stream");
    let messages = wiremock::Mock::given(method("POST")).and(path("/v1/messages"));
    messages.respond_with(ok).mount(&server).await;
    let base = format!("{}/v1", server.uri());
    let provider = crate::AnthropicProvider::with_base_url("k", "claude-sonnet-5-5", base);
    (server, LlmClient::with_provider(provider))
}

/// Every body `server` received, in order.
async fn bodies(server: &wiremock::MockServer) -> Vec<Value> {
    let requests = server.received_requests().await.unwrap();
    let parse = |r: &wiremock::Request| serde_json::from_slice(&r.body).unwrap();
    requests.iter().map(parse).collect()
}

/// `complete` (the `LlmChat::complete` port, `OneShotCompleter::complete`)
/// and `complete_with_max_tokens` send one message that no later request
/// repeats: the system prompt carries the breakpoint, the message none, so
/// no call pays the cache-write rate on its own content.
#[tokio::test]
async fn plain_completions_cache_the_system_prompt_only() {
    let (server, client) = anthropic_fake().await;
    assert_eq!(client.complete("judge", "answer A").await.unwrap(), "ok");
    let capped = client
        .complete_with_max_tokens("judge", "answer B", 7)
        .await;
    assert_eq!(capped.unwrap(), "ok");
    let (_, usage) = client
        .complete_with_usage("judge", "answer C")
        .await
        .unwrap();
    assert_eq!(usage.input_tokens, 9);

    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 3);
    for (body, user) in sent.iter().zip(["answer A", "answer B", "answer C"]) {
        assert_eq!(body["system"][0]["text"], "judge");
        assert_eq!(
            body["system"][0]["cache_control"],
            json!({"type": "ephemeral"})
        );
        assert_eq!(body["messages"], json!([{"role": "user", "content": user}]));
        assert!(body.get("tools").is_none());
    }
    assert_eq!(sent[1]["max_tokens"], 7);
}

/// The eval judges and the solver send an empty system prompt: then no
/// breakpoint is placed at all.
#[tokio::test]
async fn a_plain_completion_with_no_system_prompt_caches_nothing() {
    let (server, client) = anthropic_fake().await;
    client.complete("", "the whole judge prompt").await.unwrap();
    let body = bodies(&server).await.remove(0);
    assert_eq!(body["system"], json!([]));
    assert!(!body.to_string().contains("cache_control"), "{body}");
}

/// `content` blocks of `body`'s messages without their `cache_control`.
fn unmarked(mut body: Value) -> Value {
    for message in body["messages"].as_array_mut().unwrap() {
        for block in message["content"].as_array_mut().unwrap() {
            block.as_object_mut().unwrap().remove("cache_control");
        }
    }
    body
}

/// The one-shot body is the conversation body less the message
/// breakpoint, byte for byte, for words and for pictures: nothing else a
/// helper sends (system, cap, thinking switch, schema) moves.
#[test]
fn a_one_shot_body_is_the_conversation_body_less_the_message_breakpoint() {
    let p = crate::AnthropicProvider::new("k", "claude-sonnet-5-5");
    let words = json!({"role": "user", "content": [{"type": "text", "text": "answer A"}]});
    let picture = crate::ImageInput::png(vec![0x89, b'P', b'N', b'G']);
    let pictures = crate::ImageWire::Anthropic.message("what changed?", &[picture]);
    let off = crate::ThinkingConfig::Off;
    for message in [words, pictures] {
        for cap in [None, Some(64)] {
            let one_shot = p.one_shot_body("judge", &message, None, cap);
            let messages = std::slice::from_ref(&message);
            let turn = p.build_request_body("judge", "", messages, &[], &off, None, cap);
            assert_ne!(one_shot, turn, "the conversation marks its message");
            assert_eq!(one_shot, unmarked(turn));
        }
    }
}
