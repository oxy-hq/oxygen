use super::*;

// ── Test 13: Anthropic render_chart tool_use / tool_result pairing ────────
//
// Reproduces the real-world Anthropic error:
//   "messages.1: `tool_use` ids were found without `tool_result` blocks
//    immediately after"
//
// The interpreting state uses `response_schema: None`, so the tool loop
// must construct a correct assistant(tool_use) → user(tool_result) pair.
// Unlike clarifying/solving which exit via the schema-tool intercept
// path, interpreting relies on the model returning plain text to
// terminate.

#[tokio::test]
async fn anthropic_render_chart_tool_use_result_pairing() {
    let captured = Arc::new(Mutex::new(Vec::new()));

    let provider = AnthropicMockProvider::new(
        vec![
            // Round 0: model returns text + render_chart tool call.
            vec![
                Ok(Chunk::Text(
                    "Let me create a visualization of your workout data.".into(),
                )),
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "toolu_01C7NNbixDyhaRtZvWL36JmR".into(),
                    name: "render_chart".into(),
                    input: json!({
                        "chart_type": "bar",
                        "data": {
                            "columns": ["Day of Week", "Strength", "Climbing", "Cardio"],
                            "rows": [
                                ["Monday", "4", "4", "0"],
                                ["Tuesday", "3", "0", "1"],
                                ["Wednesday", "0", "0", "2"],
                                ["Thursday", "4", "0", "0"],
                                ["Friday", "0", "3", "1"]
                            ]
                        }
                    }),
                    provider_data: None,
                })),
                Ok(Chunk::Done(Usage {
                    input_tokens: 200,
                    output_tokens: 80,
                    ..Default::default()
                })),
            ],
            // Round 1: model returns final text answer (no tool calls).
            vec![
                Ok(Chunk::Text(
                    "Monday is your most active day with 8 total sessions.".into(),
                )),
                Ok(Chunk::Done(Usage {
                    input_tokens: 300,
                    output_tokens: 40,
                    ..Default::default()
                })),
            ],
        ],
        captured.clone(),
    );

    let client = LlmClient::with_provider(provider);

    let output = client
        .run_with_tools::<(), _>(
            "You are an analytics interpreter.",
            "What day do I work out most?",
            &[ToolDef {
                name: "render_chart",
                description: "Render a chart from data. Returns {chart_url}.",
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "data": {"type": "object"},
                        "chart_type": {"type": "string"}
                    },
                    "required": ["data", "chart_type"]
                }),
                ..Default::default()
            }],
            |name: String, params| {
                assert_eq!(name, "render_chart");
                let ct = params["chart_type"]
                    .as_str()
                    .unwrap_or("unknown")
                    .to_string();
                Box::pin(async move {
                    Ok(Box::new(
                        json!({"chart_url": format!("https://charts.internal/render?type={ct}")}),
                    ) as Box<dyn ToolOutput>)
                })
            },
            &None,
            ToolLoopConfig {
                max_tool_rounds: 2,
                state: "interpreting".into(),
                thinking: ThinkingConfig::Disabled,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await
        .unwrap();

    assert_eq!(
        output.text,
        "Let me create a visualization of your workout data.\nMonday is your most active day with 8 total sessions."
    );

    let rounds = captured.lock().unwrap();
    assert_eq!(rounds.len(), 2, "expected 2 API calls (rounds)");

    assert_eq!(rounds[0].len(), 1, "round 0 should have 1 message (user)");
    assert_eq!(rounds[0][0]["role"].as_str(), Some("user"));

    // Round 1: user + assistant(tool_use) + user(tool_result).
    assert_eq!(
        rounds[1].len(),
        3,
        "round 1 should have 3 messages [user, assistant, user(tool_result)]"
    );
    assert_eq!(rounds[1][0]["role"].as_str(), Some("user"));
    assert_eq!(rounds[1][1]["role"].as_str(), Some("assistant"));
    assert_eq!(rounds[1][2]["role"].as_str(), Some("user"));

    // Verify the assistant message contains the tool_use block.
    let assistant_content = rounds[1][1]["content"]
        .as_array()
        .expect("assistant content must be an array");
    let tool_use_blocks: Vec<&Value> = assistant_content
        .iter()
        .filter(|b| b["type"].as_str() == Some("tool_use"))
        .collect();
    assert_eq!(
        tool_use_blocks.len(),
        1,
        "assistant should have exactly 1 tool_use block"
    );
    assert_eq!(
        tool_use_blocks[0]["id"].as_str(),
        Some("toolu_01C7NNbixDyhaRtZvWL36JmR")
    );

    // Verify the tool_result message has the matching ID.
    let result_content = rounds[1][2]["content"]
        .as_array()
        .expect("tool_result content must be an array");
    let result_blocks: Vec<&Value> = result_content
        .iter()
        .filter(|b| b["type"].as_str() == Some("tool_result"))
        .collect();
    assert_eq!(
        result_blocks.len(),
        1,
        "user message should have exactly 1 tool_result block"
    );
    assert_eq!(
        result_blocks[0]["tool_use_id"].as_str(),
        Some("toolu_01C7NNbixDyhaRtZvWL36JmR"),
        "tool_result must reference the same id as the tool_use"
    );

    // Verify content block ordering: Anthropic requires text to precede
    // tool_use in the assistant message (matching model generation order).
    // If this fails, the API may reject with:
    //   "tool_use ids were found without tool_result blocks"
    let block_types: Vec<&str> = assistant_content
        .iter()
        .filter_map(|b| b["type"].as_str())
        .collect();
    assert_eq!(
        block_types,
        vec!["text", "tool_use"],
        "Content block ordering: text must precede tool_use in assistant message \
         to match model generation order. Actual: {block_types:?}"
    );

    // Full structural validation.
    validate_anthropic_messages(&rounds[1]).unwrap_or_else(|e| {
        for (i, msg) in rounds[1].iter().enumerate() {
            eprintln!(
                "messages[{i}] = {}",
                serde_json::to_string_pretty(msg).unwrap()
            );
        }
        panic!("Anthropic message validation failed: {e}");
    });
}

// ── Test 14: Anthropic render_chart with thinking blocks ──────────────────
//
// When thinking is enabled (e.g. via override), the assistant message
// contains thinking blocks interleaved with tool_use.  The tool_result
// pairing must still hold.

#[tokio::test]
async fn anthropic_render_chart_with_thinking_tool_use_result_pairing() {
    let captured = Arc::new(Mutex::new(Vec::new()));

    let think_blob = json!({
        "type": "thinking",
        "thinking": "The user wants a chart of workouts.",
        "signature": "sig_test_abc"
    });

    let provider = AnthropicMockProvider::new(
        vec![
            // Round 0: thinking + tool call (no text).
            vec![
                Ok(Chunk::ThinkingSummary(String::new())),
                Ok(Chunk::ThinkingSummary(
                    "The user wants a chart of workouts.".into(),
                )),
                Ok(Chunk::RawBlock(ContentBlock::Thinking {
                    provider_data: think_blob.clone(),
                })),
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "toolu_think_test".into(),
                    name: "render_chart".into(),
                    input: json!({"chart_type": "bar", "data": {"columns": ["A"], "rows": [["1"]]}}),
                    provider_data: None,
                })),
                Ok(Chunk::Done(Usage::default())),
            ],
            // Round 1: final text.
            vec![
                Ok(Chunk::Text("Here is the analysis.".into())),
                Ok(Chunk::Done(Usage {
                    input_tokens: 50,
                    output_tokens: 10,
                    ..Default::default()
                })),
            ],
        ],
        captured.clone(),
    );

    let client = LlmClient::with_provider(provider);

    let output = client
        .run_with_tools::<(), _>(
            "system",
            "user",
            &[ToolDef {
                name: "render_chart",
                description: "Render a chart.",
                parameters: json!({"type": "object"}),
                ..Default::default()
            }],
            |_, _| {
                Box::pin(async {
                    Ok(
                        Box::new(json!({"chart_url": "https://charts.internal/render?type=bar"}))
                            as Box<dyn ToolOutput>,
                    )
                })
            },
            &None,
            ToolLoopConfig {
                max_tool_rounds: 2,
                state: "interpreting".into(),
                thinking: ThinkingConfig::Adaptive,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await
        .unwrap();

    assert_eq!(output.text, "Here is the analysis.");

    let rounds = captured.lock().unwrap();
    assert_eq!(rounds.len(), 2);

    // Round 1 messages: user, assistant(thinking + tool_use), user(tool_result).
    assert_eq!(rounds[1].len(), 3);

    // The assistant message must contain both thinking and tool_use blocks.
    let assistant_content = rounds[1][1]["content"].as_array().unwrap();
    let block_types: Vec<&str> = assistant_content
        .iter()
        .filter_map(|b| b["type"].as_str())
        .collect();
    assert!(
        block_types.contains(&"thinking"),
        "assistant should include thinking block: {block_types:?}"
    );
    assert!(
        block_types.contains(&"tool_use"),
        "assistant should include tool_use block: {block_types:?}"
    );

    // Full structural validation — thinking blocks must not break pairing.
    validate_anthropic_messages(&rounds[1]).unwrap_or_else(|e| {
        for (i, msg) in rounds[1].iter().enumerate() {
            eprintln!(
                "messages[{i}] = {}",
                serde_json::to_string_pretty(msg).unwrap()
            );
        }
        panic!("Anthropic message validation failed: {e}");
    });
}

// ── Test 15: Anthropic two render_chart calls in one turn ─────────────────
//
// If the model issues two tool_use calls in a single assistant turn,
// both must have matching tool_result entries.

#[tokio::test]
async fn anthropic_two_tool_calls_both_get_tool_results() {
    let captured = Arc::new(Mutex::new(Vec::new()));

    let provider = AnthropicMockProvider::new(
        vec![
            // Round 0: two render_chart calls.
            vec![
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "toolu_aaa".into(),
                    name: "render_chart".into(),
                    input: json!({"chart_type": "bar", "data": {"columns": ["A"], "rows": [["1"]]}}),
                    provider_data: None,
                })),
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "toolu_bbb".into(),
                    name: "render_chart".into(),
                    input: json!({"chart_type": "line", "data": {"columns": ["B"], "rows": [["2"]]}}),
                    provider_data: None,
                })),
                Ok(Chunk::Done(Usage::default())),
            ],
            // Round 1: final text.
            vec![
                Ok(Chunk::Text("Two charts rendered.".into())),
                Ok(Chunk::Done(Usage::default())),
            ],
        ],
        captured.clone(),
    );

    let client = LlmClient::with_provider(provider);
    let mut calls = Vec::new();

    let output = client
        .run_with_tools::<(), _>(
            "system",
            "user",
            &[ToolDef {
                name: "render_chart",
                description: "Render a chart.",
                parameters: json!({"type": "object"}),
                ..Default::default()
            }],
            |name: String, _| {
                calls.push(name);
                Box::pin(async { Ok(Box::new(json!({"chart_url": "ok"})) as Box<dyn ToolOutput>) })
            },
            &None,
            ToolLoopConfig {
                max_tool_rounds: 3,
                state: "interpreting".into(),
                thinking: ThinkingConfig::Disabled,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await
        .unwrap();

    assert_eq!(output.text, "Two charts rendered.");
    assert_eq!(calls, vec!["render_chart", "render_chart"]);

    let rounds = captured.lock().unwrap();

    // Round 1 messages must have tool_results for BOTH tool_use ids.
    let result_content = rounds[1][2]["content"].as_array().unwrap();
    let result_ids: Vec<&str> = result_content
        .iter()
        .filter_map(|b| b["tool_use_id"].as_str())
        .collect();
    assert!(
        result_ids.contains(&"toolu_aaa"),
        "missing tool_result for toolu_aaa: {result_ids:?}"
    );
    assert!(
        result_ids.contains(&"toolu_bbb"),
        "missing tool_result for toolu_bbb: {result_ids:?}"
    );

    validate_anthropic_messages(&rounds[1]).unwrap_or_else(|e| {
        for (i, msg) in rounds[1].iter().enumerate() {
            eprintln!(
                "messages[{i}] = {}",
                serde_json::to_string_pretty(msg).unwrap()
            );
        }
        panic!("Anthropic message validation failed: {e}");
    });
}

// ── Test 16: Anthropic multi-round tool calls ─────────────────────────────
//
// The model calls render_chart in round 0, gets the result, then calls
// it again in round 1 with different params.  Both rounds must have
// correct pairing.  The third-round final messages must satisfy the
// constraint for ALL previous tool_use/tool_result pairs.

#[tokio::test]
async fn anthropic_multi_round_tool_calls_all_paired() {
    let captured = Arc::new(Mutex::new(Vec::new()));

    let provider = AnthropicMockProvider::new(
        vec![
            // Round 0: first render_chart.
            vec![
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "toolu_r0".into(),
                    name: "render_chart".into(),
                    input: json!({"chart_type": "bar", "data": {"columns": ["X"], "rows": [["1"]]}}),
                    provider_data: None,
                })),
                Ok(Chunk::Done(Usage::default())),
            ],
            // Round 1: second render_chart.
            vec![
                Ok(Chunk::Text("Let me also show a line chart.".into())),
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "toolu_r1".into(),
                    name: "render_chart".into(),
                    input: json!({"chart_type": "line", "data": {"columns": ["X"], "rows": [["2"]]}}),
                    provider_data: None,
                })),
                Ok(Chunk::Done(Usage::default())),
            ],
            // Round 2: final text.
            vec![
                Ok(Chunk::Text("Analysis complete.".into())),
                Ok(Chunk::Done(Usage::default())),
            ],
        ],
        captured.clone(),
    );

    let client = LlmClient::with_provider(provider);

    let output = client
        .run_with_tools::<(), _>(
            "system",
            "user",
            &[ToolDef {
                name: "render_chart",
                description: "Render a chart.",
                parameters: json!({"type": "object"}),
                ..Default::default()
            }],
            |_, _| {
                Box::pin(async { Ok(Box::new(json!({"chart_url": "ok"})) as Box<dyn ToolOutput>) })
            },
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
        .unwrap();

    assert_eq!(
        output.text,
        "Let me also show a line chart.\nAnalysis complete."
    );

    let rounds = captured.lock().unwrap();
    assert_eq!(rounds.len(), 3, "expected 3 API calls");

    // Validate EVERY round's messages (the full conversation grows each
    // round, so the final round has messaging from all previous rounds).
    for (round_idx, round_msgs) in rounds.iter().enumerate() {
        validate_anthropic_messages(round_msgs).unwrap_or_else(|e| {
            eprintln!("=== Round {round_idx} messages ===");
            for (i, msg) in round_msgs.iter().enumerate() {
                eprintln!(
                    "  messages[{i}] = {}",
                    serde_json::to_string_pretty(msg).unwrap()
                );
            }
            panic!("Anthropic message validation failed on round {round_idx}: {e}");
        });
    }
}
