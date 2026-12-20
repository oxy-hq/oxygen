use super::*;

// ── MaxTokensReached / MaxToolRoundsReached suspension tests ─────────────

/// When the model emits text and then stops with `StopReason::MaxTokens`,
/// `run_with_tools` must return `LlmError::MaxTokensReached` with the
/// partial text and the budget that was exhausted.
#[tokio::test]
async fn text_truncated_by_max_tokens_returns_max_tokens_reached() {
    let provider = MockProvider::new(vec![vec![
        Ok(Chunk::Text("Partial answer".into())),
        Ok(Chunk::Done(Usage {
            input_tokens: 10,
            output_tokens: 4096,
            stop_reason: StopReason::MaxTokens,
            ..Default::default()
        })),
    ]]);

    let client = LlmClient::with_provider(provider);
    let result = client
        .run_with_tools::<(), _>(
            "system",
            "user",
            &[],
            |_, _| Box::pin(async { Ok(Box::new(Value::Null) as Box<dyn ToolOutput>) }),
            &None,
            ToolLoopConfig {
                max_tool_rounds: 5,
                state: "test".into(),
                thinking: ThinkingConfig::Disabled,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await;

    match result {
        Err(LlmError::MaxTokensReached {
            partial_text,
            current_max_tokens,
            ..
        }) => {
            assert_eq!(partial_text, "Partial answer");
            // DEFAULT_MAX_TOKENS is 4096 when no override is set
            assert_eq!(current_max_tokens, 4096);
        }
        other => panic!("expected MaxTokensReached, got: {other:?}"),
    }
}

/// `MaxTokensReached.prior_messages` must include an assistant message
/// containing the truncated text so the resume context is complete.
#[tokio::test]
async fn max_tokens_reached_prior_messages_contains_truncated_assistant_turn() {
    let captured = Arc::new(Mutex::new(Vec::<Vec<Value>>::new()));
    let provider = AnthropicMockProvider::new(
        vec![vec![
            Ok(Chunk::Text("Partial".into())),
            Ok(Chunk::Done(Usage {
                input_tokens: 5,
                output_tokens: 4096,
                stop_reason: StopReason::MaxTokens,
                ..Default::default()
            })),
        ]],
        Arc::clone(&captured),
    );

    let client = LlmClient::with_provider(provider);
    let result = client
        .run_with_tools::<(), _>(
            "system",
            "user question",
            &[],
            |_, _| Box::pin(async { Ok(Box::new(Value::Null) as Box<dyn ToolOutput>) }),
            &None,
            ToolLoopConfig {
                max_tool_rounds: 5,
                state: "test".into(),
                thinking: ThinkingConfig::Disabled,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await;

    let prior = match result {
        Err(LlmError::MaxTokensReached { prior_messages, .. }) => prior_messages,
        other => panic!("expected MaxTokensReached, got: {other:?}"),
    };

    // prior_messages = [user_message, assistant_message_with_partial_text]
    assert_eq!(
        prior.len(),
        2,
        "prior_messages should be [user, asst(partial)]"
    );
    let last = prior.last().unwrap();
    assert_eq!(last["role"].as_str(), Some("assistant"));
    let text_in_asst = last["content"]
        .as_array()
        .and_then(|arr| arr.iter().find(|b| b["type"].as_str() == Some("text")))
        .and_then(|b| b["text"].as_str())
        .unwrap_or("");
    assert_eq!(text_in_asst, "Partial");
}

/// `build_continue_messages` must append a user turn with "Please continue."
/// so the LLM resumes generation from where it was cut off.
#[test]
fn build_continue_messages_appends_please_continue_user_turn() {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let _client =
        LlmClient::with_provider(AnthropicMockProvider::new(vec![], Arc::clone(&captured)));

    let prior = vec![
        json!({"role": "user", "content": "What is revenue?"}),
        json!({"role": "assistant", "content": [{"type": "text", "text": "Revenue is..."}]}),
    ];
    let continued = LlmClient::build_continue_messages(&prior);

    assert_eq!(continued.len(), 3, "should be prior + 1 user message");
    let last = continued.last().unwrap();
    assert_eq!(last["role"].as_str(), Some("user"));
    assert_eq!(last["content"].as_str(), Some("Please continue."));
}

/// When tool rounds are exhausted, `run_with_tools` must return
/// `LlmError::MaxToolRoundsReached` with the round count.
#[tokio::test]
async fn tool_rounds_exhausted_returns_max_tool_rounds_reached() {
    // 3 rounds of tool calls — max_tool_rounds = 2, so after round 2 we should
    // hit the limit on the *third* model response's tool-call batch.
    let provider = AnthropicMockProvider::new(
        vec![
            // Round 0
            vec![
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "tc0".into(),
                    name: "noop".into(),
                    input: json!({}),
                    provider_data: None,
                })),
                Ok(Chunk::Done(Usage {
                    ..Default::default()
                })),
            ],
            // Round 1
            vec![
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "tc1".into(),
                    name: "noop".into(),
                    input: json!({}),
                    provider_data: None,
                })),
                Ok(Chunk::Done(Usage {
                    ..Default::default()
                })),
            ],
            // Round 2 — hits limit (rounds >= max_tool_rounds=2)
            vec![
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "tc2".into(),
                    name: "noop".into(),
                    input: json!({}),
                    provider_data: None,
                })),
                Ok(Chunk::Done(Usage {
                    ..Default::default()
                })),
            ],
        ],
        Arc::new(Mutex::new(vec![])),
    );

    let client = LlmClient::with_provider(provider);
    let result = client
        .run_with_tools::<(), _>(
            "system",
            "user",
            &[ToolDef {
                name: "noop",
                description: "does nothing",
                parameters: json!({"type": "object"}),
                ..Default::default()
            }],
            |_, _| Box::pin(async { Ok(Box::new(json!({})) as Box<dyn ToolOutput>) }),
            &None,
            ToolLoopConfig {
                max_tool_rounds: 2,
                state: "test".into(),
                thinking: ThinkingConfig::Disabled,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await;

    match result {
        Err(LlmError::MaxToolRoundsReached { rounds, .. }) => {
            assert_eq!(rounds, 2, "should report the configured limit");
        }
        other => panic!("expected MaxToolRoundsReached, got: {other:?}"),
    }
}

/// `MaxToolRoundsReached.prior_messages` is the history *before* the
/// current (unanswered) model tool request — the round that triggered the
/// limit should not be appended.
#[tokio::test]
async fn max_tool_rounds_prior_messages_excludes_current_tool_request() {
    let captured = Arc::new(Mutex::new(Vec::<Vec<Value>>::new()));
    let provider = AnthropicMockProvider::new(
        vec![
            // Round 0: tool call + result → messages grows to [user, asst, result]
            vec![
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "tc0".into(),
                    name: "noop".into(),
                    input: json!({}),
                    provider_data: None,
                })),
                Ok(Chunk::Done(Usage {
                    ..Default::default()
                })),
            ],
            // Round 1 (rounds==1 >= max_tool_rounds==1): triggers the limit
            vec![
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "tc1".into(),
                    name: "noop".into(),
                    input: json!({}),
                    provider_data: None,
                })),
                Ok(Chunk::Done(Usage {
                    ..Default::default()
                })),
            ],
        ],
        Arc::clone(&captured),
    );

    let client = LlmClient::with_provider(provider);
    let result = client
        .run_with_tools::<(), _>(
            "system",
            "user",
            &[ToolDef {
                name: "noop",
                description: "no-op",
                parameters: json!({"type": "object"}),
                ..Default::default()
            }],
            |_, _| Box::pin(async { Ok(Box::new(json!({})) as Box<dyn ToolOutput>) }),
            &None,
            ToolLoopConfig {
                max_tool_rounds: 1,
                state: "test".into(),
                thinking: ThinkingConfig::Disabled,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await;

    let prior = match result {
        Err(LlmError::MaxToolRoundsReached { prior_messages, .. }) => prior_messages,
        other => panic!("expected MaxToolRoundsReached, got: {other:?}"),
    };

    // [user, asst(tc0), result(tc0)] — 3 messages; the second model response
    // (tc1) was NOT appended because the limit fires before processing it.
    assert_eq!(
        prior.len(),
        3,
        "prior_messages should be [user, asst(tc0), result(tc0)]; got {prior:?}"
    );
}

/// Resume from `MaxTokensReached`: `build_continue_messages` produces messages
/// where the last user turn says "Please continue." and the Anthropic
/// tool-use constraints are satisfied throughout.
#[tokio::test]
async fn max_tokens_resume_via_build_continue_messages_is_valid() {
    let captured = Arc::new(Mutex::new(Vec::<Vec<Value>>::new()));
    let provider = AnthropicMockProvider::new(
        vec![vec![
            Ok(Chunk::Text("Truncated answer".into())),
            Ok(Chunk::Done(Usage {
                stop_reason: StopReason::MaxTokens,
                ..Default::default()
            })),
        ]],
        Arc::clone(&captured),
    );

    let client = LlmClient::with_provider(provider);
    let result = client
        .run_with_tools::<(), _>(
            "system",
            "original question",
            &[],
            |_, _| Box::pin(async { Ok(Box::new(Value::Null) as Box<dyn ToolOutput>) }),
            &None,
            ToolLoopConfig {
                max_tool_rounds: 5,
                state: "test".into(),
                thinking: ThinkingConfig::Disabled,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await;

    let (partial_text, prior) = match result {
        Err(LlmError::MaxTokensReached {
            partial_text,
            prior_messages,
            ..
        }) => (partial_text, prior_messages),
        other => panic!("expected MaxTokensReached, got: {other:?}"),
    };
    assert_eq!(partial_text, "Truncated answer");

    // Simulate the caller (solver) invoking build_continue_messages.
    let resume_msgs = LlmClient::build_continue_messages(&prior);

    // Structure: [user(original), asst(partial), user("Please continue.")]
    assert_eq!(resume_msgs.len(), 3);
    let last = resume_msgs.last().unwrap();
    assert_eq!(last["role"].as_str(), Some("user"));
    assert_eq!(last["content"].as_str(), Some("Please continue."));
}
