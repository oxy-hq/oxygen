use super::*;

// ── Test: Thinking-only + MaxTokens triggers retry with doubled budget ────

#[tokio::test]
async fn thinking_only_max_tokens_retries_with_doubled_budget() {
    let provider = MockProvider::new(vec![
        // Round 1: thinking-only, truncated
        vec![
            Ok(Chunk::ThinkingSummary("Reasoning…".into())),
            Ok(Chunk::RawBlock(ContentBlock::Thinking {
                provider_data: json!({"type":"thinking","thinking":"...","signature":"sig"}),
            })),
            Ok(Chunk::Done(Usage {
                input_tokens: 100,
                output_tokens: 16384,
                stop_reason: StopReason::MaxTokens,
                ..Default::default()
            })),
        ],
        // Round 2: thinking + text, successful
        vec![
            Ok(Chunk::ThinkingSummary("More reasoning.".into())),
            Ok(Chunk::RawBlock(ContentBlock::Thinking {
                provider_data: json!({"type":"thinking","thinking":"...","signature":"sig2"}),
            })),
            Ok(Chunk::Text("Final answer".into())),
            Ok(Chunk::Done(Usage {
                input_tokens: 200,
                output_tokens: 500,
                stop_reason: StopReason::EndTurn,
                ..Default::default()
            })),
        ],
    ]);

    let client = LlmClient::with_provider(provider);
    let output = client
        .run_with_tools::<(), _>(
            "system",
            "user",
            &[],
            |_, _| Box::pin(async { Ok(Box::new(Value::Null) as Box<dyn ToolOutput>) }),
            &None,
            ToolLoopConfig {
                max_tool_rounds: 5,
                state: "interpreting".into(),
                thinking: ThinkingConfig::Disabled,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await
        .expect("should succeed after retry");

    assert_eq!(output.text, "Final answer");
    assert!(output.thinking_summary.is_some());
}

// ── Test: Thinking-only + MaxTokens exhausts retries → EmptyResponse ──────

#[tokio::test]
async fn thinking_only_max_tokens_exhausted_returns_error() {
    let provider = MockProvider::new(vec![
        vec![
            Ok(Chunk::ThinkingSummary("Thinking…".into())),
            Ok(Chunk::RawBlock(ContentBlock::Thinking {
                provider_data: json!({"type":"thinking","thinking":"...","signature":"sig"}),
            })),
            Ok(Chunk::Done(Usage {
                input_tokens: 100,
                output_tokens: 16384,
                stop_reason: StopReason::MaxTokens,
                ..Default::default()
            })),
        ],
        vec![
            Ok(Chunk::ThinkingSummary("Still thinking…".into())),
            Ok(Chunk::RawBlock(ContentBlock::Thinking {
                provider_data: json!({"type":"thinking","thinking":"...","signature":"sig2"}),
            })),
            Ok(Chunk::Done(Usage {
                input_tokens: 200,
                output_tokens: 32768,
                stop_reason: StopReason::MaxTokens,
                ..Default::default()
            })),
        ],
    ]);

    let client = LlmClient::with_provider(provider);
    let result = client
        .run_with_tools::<(), _>(
            "system",
            "user",
            &[],
            |_, _| Box::pin(async { Ok(Box::new(Value::Null) as Box<dyn ToolOutput>) }),
            &None,
            ToolLoopConfig {
                max_tool_rounds: 1,
                state: "interpreting".into(),
                thinking: ThinkingConfig::Disabled,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await;

    match result {
        Err(LlmError::EmptyResponse { reason }) => {
            assert!(
                reason.contains("max_tokens"),
                "expected max_tokens in reason, got: {reason}"
            );
        }
        other => panic!("expected EmptyResponse error, got: {other:?}"),
    }
}
