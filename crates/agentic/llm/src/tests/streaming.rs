use super::*;

// ── Test 1: ThinkingSummary → Text → Done ─────────────────────────────────

#[tokio::test]
async fn thinking_then_text_emits_correct_events() {
    let provider = MockProvider::new(vec![vec![
        Ok(Chunk::ThinkingSummary(String::new())), // block start signal
        Ok(Chunk::ThinkingSummary("I need to think.".into())),
        Ok(Chunk::ThinkingSummary(" More reasoning.".into())),
        Ok(Chunk::RawBlock(ContentBlock::Thinking {
            provider_data: json!({"type":"thinking","thinking":"...","signature":"sig"}),
        })),
        Ok(Chunk::Text(String::new())), // text block start signal
        Ok(Chunk::Text("Hello ".into())),
        Ok(Chunk::Text("world".into())),
        Ok(Chunk::Done(Usage {
            input_tokens: 10,
            output_tokens: 20,
            ..Default::default()
        })),
    ]]);

    let client = LlmClient::with_provider(provider);
    let (tx, rx) = mpsc::channel::<Event<()>>(64);
    let events: Option<EventStream<()>> = Some(tx);

    let output = client
        .run_with_tools::<(), _>(
            "system",
            "user",
            &[],
            |_, _| Box::pin(async { Ok(Box::new(Value::Null) as Box<dyn ToolOutput>) }),
            &events,
            ToolLoopConfig {
                state: "solving".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    assert_eq!(output.text, "Hello world");
    assert_eq!(
        output.thinking_summary.as_deref(),
        Some("I need to think. More reasoning.")
    );

    drop(events);
    let tags = drain_events(rx).await;

    assert_eq!(
        tags,
        vec![
            "LlmStart",
            "ThinkingStart",
            "ThinkingToken",
            "ThinkingToken",
            "ThinkingEnd",
            "LlmToken",
            "LlmToken",
            "LlmEnd",
        ],
        "event order mismatch: {tags:?}"
    );
}

// ── Test 2: Tool call then second round ───────────────────────────────────

#[tokio::test]
async fn tool_call_round_then_final_text() {
    let provider = MockProvider::new(vec![
        // Round 1: tool call
        vec![
            Ok(Chunk::Text("Checking ".into())),
            Ok(Chunk::ToolCall(ToolCallChunk {
                id: "tc1".into(),
                name: "dry_run".into(),
                input: json!({"sql": "SELECT 1"}),
                provider_data: None,
            })),
            Ok(Chunk::Done(Usage {
                input_tokens: 10,
                output_tokens: 5,
                ..Default::default()
            })),
        ],
        // Round 2: final text
        vec![
            Ok(Chunk::Text("Done.".into())),
            Ok(Chunk::Done(Usage {
                input_tokens: 15,
                output_tokens: 3,
                ..Default::default()
            })),
        ],
    ]);

    let client = LlmClient::with_provider(provider);
    let (tx, rx) = mpsc::channel::<Event<()>>(64);
    let events: Option<EventStream<()>> = Some(tx);

    let mut executed: Vec<String> = Vec::new();

    let output = client
        .run_with_tools(
            "system",
            "user",
            &[],
            |name: String, _| {
                executed.push(name);
                Box::pin(async { Ok(Box::new(json!({"valid": true})) as Box<dyn ToolOutput>) })
            },
            &events,
            ToolLoopConfig {
                max_tool_rounds: 5,
                state: "solving".into(),
                thinking: ThinkingConfig::Disabled,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await
        .unwrap();

    assert_eq!(output.text, "Checking \nDone.");
    assert_eq!(executed, vec!["dry_run"]);

    drop(events);
    let tags = drain_events(rx).await;

    assert_eq!(
        tags,
        vec![
            "LlmStart",
            "LlmToken", // "Checking "
            "LlmEnd",   // round 1 end
            "ToolCall",
            "ToolResult",
            "LlmStart", // round 2 start
            "LlmToken", // "Done."
            "LlmEnd",   // round 2 end
        ],
        "event order mismatch: {tags:?}"
    );
}

// ── Test 3: Interleaved thinking (ThinkingStart/End pairs twice) ──────────

#[tokio::test]
async fn interleaved_thinking_emits_two_thinking_pairs() {
    let provider = MockProvider::new(vec![
        // Round 1: thinking → tool call
        vec![
            Ok(Chunk::ThinkingSummary(String::new())),
            Ok(Chunk::ThinkingSummary("Round 1 thought.".into())),
            Ok(Chunk::RawBlock(ContentBlock::Thinking {
                provider_data: json!({"type":"thinking","thinking":"...","signature":"s1"}),
            })),
            Ok(Chunk::ToolCall(ToolCallChunk {
                id: "tc1".into(),
                name: "search_catalog".into(),
                input: json!({"queries": ["rev"]}),
                provider_data: None,
            })),
            Ok(Chunk::Done(Usage::default())),
        ],
        // Round 2: thinking → final text
        vec![
            Ok(Chunk::ThinkingSummary(String::new())),
            Ok(Chunk::ThinkingSummary("Round 2 thought.".into())),
            Ok(Chunk::RawBlock(ContentBlock::Thinking {
                provider_data: json!({"type":"thinking","thinking":"...","signature":"s2"}),
            })),
            Ok(Chunk::Text("Final answer.".into())),
            Ok(Chunk::Done(Usage {
                input_tokens: 20,
                output_tokens: 10,
                ..Default::default()
            })),
        ],
    ]);

    let client = LlmClient::with_provider(provider);
    let (tx, rx) = mpsc::channel::<Event<()>>(64);
    let events: Option<EventStream<()>> = Some(tx);

    let output = client
        .run_with_tools(
            "system",
            "user",
            &[],
            |_, _| Box::pin(async { Ok(Box::new(json!([])) as Box<dyn ToolOutput>) }),
            &events,
            ToolLoopConfig {
                max_tool_rounds: 5,
                state: "solving".into(),
                thinking: ThinkingConfig::Adaptive,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await
        .unwrap();

    assert_eq!(output.text, "Final answer.");

    drop(events);
    let tags = drain_events(rx).await;

    // ThinkingStart/End must appear twice — once per round.
    let thinking_starts = tags
        .iter()
        .filter(|t| t.as_str() == "ThinkingStart")
        .count();
    let thinking_ends = tags.iter().filter(|t| t.as_str() == "ThinkingEnd").count();
    assert_eq!(
        thinking_starts, 2,
        "expected 2 ThinkingStart events: {tags:?}"
    );
    assert_eq!(thinking_ends, 2, "expected 2 ThinkingEnd events: {tags:?}");
}

// ── Test 4: Mid-stream error — LlmEnd still fires ─────────────────────────

#[tokio::test]
async fn stream_error_emits_llm_end_before_propagating() {
    let provider = MockProvider::new(vec![vec![
        Ok(Chunk::Text("partial".into())),
        Err(LlmError::Http("connection reset".into())),
    ]]);

    let client = LlmClient::with_provider(provider);
    let (tx, rx) = mpsc::channel::<Event<()>>(64);
    let events: Option<EventStream<()>> = Some(tx);

    let result = client
        .run_with_tools::<(), _>(
            "system",
            "user",
            &[],
            |_, _| Box::pin(async { Ok(Box::new(Value::Null) as Box<dyn ToolOutput>) }),
            &events,
            ToolLoopConfig {
                state: "solving".into(),
                ..Default::default()
            },
        )
        .await;

    assert!(
        matches!(result, Err(LlmError::Http(_))),
        "expected Http error, got {result:?}"
    );

    drop(events);
    let tags = drain_events(rx).await;

    assert!(
        tags.contains(&"LlmStart".to_string()),
        "LlmStart missing: {tags:?}"
    );
    assert!(
        tags.contains(&"LlmEnd".to_string()),
        "LlmEnd missing after error: {tags:?}"
    );
}

// ── Test 5: MaxToolRoundsReached ──────────────────────────────────────────

#[tokio::test]
async fn max_tool_rounds_exceeded() {
    // Every round returns a tool call — loop never terminates naturally.
    let rounds: Vec<Vec<Result<Chunk, LlmError>>> = (0..10)
        .map(|i| {
            vec![
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: format!("id_{i}"),
                    name: "search_catalog".into(),
                    input: json!({"queries": ["rev"]}),
                    provider_data: None,
                })),
                Ok(Chunk::Done(Usage::default())),
            ]
        })
        .collect();

    let provider = MockProvider::new(rounds);
    let client = LlmClient::with_provider(provider);

    let result = client
        .run_with_tools::<(), _>(
            "system",
            "user",
            &[],
            |_, _| Box::pin(async { Ok(Box::new(json!([])) as Box<dyn ToolOutput>) }),
            &None,
            ToolLoopConfig {
                max_tool_rounds: 3,
                state: "clarifying".into(),
                thinking: ThinkingConfig::Disabled,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await;

    assert!(
        matches!(
            result,
            Err(LlmError::MaxToolRoundsReached { rounds: 3, .. })
        ),
        "expected MaxToolRoundsReached(3), got {result:?}"
    );
}

// ── Test 6: Blob preservation — raw_blocks passed back on continuation ────

#[tokio::test]
async fn thinking_raw_blocks_preserved_in_tool_continuation() {
    let sig_blob = json!({
        "type": "thinking",
        "thinking": "I should call the tool.",
        "signature": "sig_abc123"
    });

    let provider = MockProvider::new(vec![
        // Round 1: thinking + tool call
        vec![
            Ok(Chunk::ThinkingSummary("I should call the tool.".into())),
            Ok(Chunk::RawBlock(ContentBlock::Thinking {
                provider_data: sig_blob.clone(),
            })),
            Ok(Chunk::ToolCall(ToolCallChunk {
                id: "tc1".into(),
                name: "dry_run".into(),
                input: json!({"sql": "SELECT 1"}),
                provider_data: None,
            })),
            Ok(Chunk::Done(Usage::default())),
        ],
        // Round 2: final text (no more thinking)
        vec![
            Ok(Chunk::Text("Revenue is high.".into())),
            Ok(Chunk::Done(Usage {
                input_tokens: 30,
                output_tokens: 5,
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
            |_, _| Box::pin(async { Ok(Box::new(json!({"valid": true})) as Box<dyn ToolOutput>) }),
            &None,
            ToolLoopConfig {
                max_tool_rounds: 5,
                state: "solving".into(),
                thinking: ThinkingConfig::Adaptive,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await
        .unwrap();

    assert_eq!(output.text, "Revenue is high.");
    // Final round had no thinking, so summary is None.
    assert!(output.thinking_summary.is_none());
    // Final round raw_content_blocks contains only the text block.
    assert!(
        output.raw_content_blocks.iter().all(|b| {
            !matches!(
                b,
                ContentBlock::Thinking { .. } | ContentBlock::RedactedThinking { .. }
            )
        }),
        "orchestrator should see no thinking blobs in final LlmOutput"
    );
}

// ── Test 7: Per-state ThinkingConfig ──────────────────────────────────────

#[test]
fn each_state_can_have_its_own_thinking_config() {
    let clarifying = ToolLoopConfig {
        max_tool_rounds: 5,
        state: "clarifying".into(),
        thinking: ThinkingConfig::Disabled,
        response_schema: None,
        max_tokens_override: None,
        sub_spec_index: None,
        system_date_hint: None,
    };
    let solving = ToolLoopConfig {
        max_tool_rounds: 3,
        state: "solving".into(),
        thinking: ThinkingConfig::Adaptive,
        response_schema: None,
        max_tokens_override: None,
        sub_spec_index: None,
        system_date_hint: None,
    };
    let interpreting = ToolLoopConfig {
        max_tool_rounds: 2,
        state: "interpreting".into(),
        thinking: ThinkingConfig::Disabled,
        response_schema: None,
        max_tokens_override: None,
        sub_spec_index: None,
        system_date_hint: None,
    };

    assert!(matches!(clarifying.thinking, ThinkingConfig::Disabled));
    assert!(matches!(solving.thinking, ThinkingConfig::Adaptive));
    assert!(matches!(interpreting.thinking, ThinkingConfig::Disabled));
}

// ── Test 8: Backpressure — slow consumer doesn't panic ────────────────────

#[tokio::test]
async fn slow_consumer_does_not_panic() {
    // Small channel buffer to simulate backpressure.
    let (tx, mut rx) = mpsc::channel::<Event<()>>(2);
    let events: Option<EventStream<()>> = Some(tx);

    let chunks: Vec<Result<Chunk, LlmError>> = (0..50)
        .map(|i| Ok(Chunk::Text(format!("token{i} "))))
        .chain(std::iter::once(Ok(Chunk::Done(Usage {
            input_tokens: 10,
            output_tokens: 50,
            ..Default::default()
        }))))
        .collect();

    let provider = MockProvider::new(vec![chunks]);
    let client = LlmClient::with_provider(provider);

    // Spawn a slow consumer that reads one event at a time.
    tokio::spawn(async move {
        while let Some(_) = rx.recv().await {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
    });

    let result = client
        .run_with_tools::<(), _>(
            "system",
            "user",
            &[],
            |_, _| Box::pin(async { Ok(Box::new(Value::Null) as Box<dyn ToolOutput>) }),
            &events,
            ToolLoopConfig {
                state: "solving".into(),
                ..Default::default()
            },
        )
        .await;

    // Should complete without panic regardless of backpressure.
    assert!(result.is_ok(), "expected Ok, got {result:?}");
}
