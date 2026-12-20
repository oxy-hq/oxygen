use super::*;

// ── OpenAI resume message tests ──────────────────────────────────────────

/// When the LLM calls `ask_user` after a tool round using the OpenAI Responses
/// API, `build_resume_messages` must produce a `function_call_output` whose
/// `call_id` matches the `ask_user` `function_call` item.
#[tokio::test]
async fn openai_ask_user_resume_after_tool_round_has_matching_call_id() {
    let captured = Arc::new(Mutex::new(Vec::<Vec<Value>>::new()));
    let provider = OpenAiMockProvider::new(
        vec![
            // Round 1: LLM calls a real tool
            vec![
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "call_abc123".into(),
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
            // Round 2: LLM calls ask_user
            vec![
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "call_KjhgxBDSLRZ9l673lOWMi20G".into(),
                    name: "ask_user".into(),
                    input: json!({"prompt": "Which date range?", "suggestions": ["Last week", "Last month"]}),
                    provider_data: None,
                })),
                Ok(Chunk::Done(Usage {
                    input_tokens: 20,
                    output_tokens: 8,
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
            "What is the revenue?",
            &[],
            |name, input| {
                Box::pin(async move {
                    if name == "ask_user" {
                        let prompt = input["prompt"].as_str().unwrap_or("").to_string();
                        let suggestions: Vec<String> = input["suggestions"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .filter_map(|v| v.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        Err(agentic_core::tools::ToolError::Suspended {
                            prompt,
                            suggestions,
                        })
                    } else {
                        Ok(
                            Box::new(json!({"columns": ["revenue"], "rows": [["1000"]]}))
                                as Box<dyn ToolOutput>,
                        )
                    }
                })
            },
            &None,
            ToolLoopConfig {
                max_tool_rounds: 5,
                state: "ground".into(),
                thinking: ThinkingConfig::Disabled,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await;

    let (prompt, suggestions, prior_messages) = match result {
        Err(LlmError::Suspended {
            prompt,
            suggestions,
            prior_messages,
        }) => (prompt, suggestions, prior_messages),
        other => panic!("expected LlmError::Suspended, got: {other:?}"),
    };
    assert_eq!(prompt, "Which date range?");

    let resume_msgs =
        client.build_resume_messages(&prior_messages, &prompt, &suggestions, "Last month");

    // The last message must be a function_call_output with the correct call_id.
    let last = resume_msgs.last().unwrap();
    assert_eq!(
        last["type"].as_str(),
        Some("function_call_output"),
        "last message should be function_call_output, got: {last}"
    );
    assert_eq!(
        last["call_id"].as_str(),
        Some("call_KjhgxBDSLRZ9l673lOWMi20G"),
        "call_id must match the ask_user function_call, got: {last}"
    );
    assert_eq!(last["output"].as_str(), Some("Last month"));

    // Full structural validation: every function_call has a matching output.
    validate_openai_messages(&resume_msgs)
        .expect("resume messages should satisfy OpenAI function_call/output pairing");
}

/// When `ask_user` is the **first** tool call (no prior rounds) with the
/// OpenAI Responses API, `build_resume_messages` should still extract the
/// correct `call_id` from the array-wrapped assistant turn.
#[tokio::test]
async fn openai_ask_user_as_first_tool_call_has_matching_call_id() {
    let captured = Arc::new(Mutex::new(Vec::<Vec<Value>>::new()));
    let provider = OpenAiMockProvider::new(
        vec![vec![
            Ok(Chunk::ToolCall(ToolCallChunk {
                id: "call_first_ask".into(),
                name: "ask_user".into(),
                input: json!({"prompt": "Which metric?", "suggestions": ["Revenue", "Users"]}),
                provider_data: None,
            })),
            Ok(Chunk::Done(Usage {
                input_tokens: 10,
                output_tokens: 5,
                ..Default::default()
            })),
        ]],
        Arc::clone(&captured),
    );
    let client = LlmClient::with_provider(provider);

    let result = client
        .run_with_tools::<(), _>(
            "system",
            "Show me data",
            &[],
            |name, input| {
                Box::pin(async move {
                    if name == "ask_user" {
                        let prompt = input["prompt"].as_str().unwrap_or("").to_string();
                        let suggestions: Vec<String> = input["suggestions"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .filter_map(|v| v.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        Err(agentic_core::tools::ToolError::Suspended {
                            prompt,
                            suggestions,
                        })
                    } else {
                        Ok(Box::new(json!({"ok": true})) as Box<dyn ToolOutput>)
                    }
                })
            },
            &None,
            ToolLoopConfig {
                max_tool_rounds: 5,
                state: "ground".into(),
                thinking: ThinkingConfig::Disabled,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await;

    let (prompt, suggestions, prior_messages) = match result {
        Err(LlmError::Suspended {
            prompt,
            suggestions,
            prior_messages,
        }) => (prompt, suggestions, prior_messages),
        other => panic!("expected LlmError::Suspended, got: {other:?}"),
    };

    let resume_msgs =
        client.build_resume_messages(&prior_messages, &prompt, &suggestions, "Revenue");

    let last = resume_msgs.last().unwrap();
    assert_eq!(last["call_id"].as_str(), Some("call_first_ask"));
    assert_eq!(last["output"].as_str(), Some("Revenue"));

    validate_openai_messages(&resume_msgs)
        .expect("resume messages should satisfy OpenAI function_call/output pairing");
}

/// Unit test for `find_suspended_tool_id` with OpenAI Responses API format
/// (array-wrapped assistant message containing function_call items).
#[test]
fn find_suspended_tool_id_openai_responses_api_format() {
    use super::super::client::find_suspended_tool_id;

    let messages = vec![
        json!({"role": "user", "content": "test"}),
        // assistant_message() returns Value::Array for OpenAI Responses API
        json!([
            {"type": "function_call", "call_id": "call_xyz", "name": "dry_run", "arguments": "{}"},
        ]),
        json!({"type": "function_call_output", "call_id": "call_xyz", "output": "ok"}),
        json!([
            {"type": "function_call", "call_id": "call_ask123", "name": "ask_user", "arguments": "{}"},
        ]),
    ];
    assert_eq!(
        find_suspended_tool_id(&messages),
        Some("call_ask123".to_string()),
    );
}

/// Unit test for `find_suspended_tool_id` with OpenAI Chat Completions format.
#[test]
fn find_suspended_tool_id_openai_chat_completions_format() {
    use super::super::client::find_suspended_tool_id;

    let messages = vec![
        json!({"role": "user", "content": "test"}),
        json!({
            "role": "assistant",
            "content": null,
            "tool_calls": [{
                "id": "call_chat_abc",
                "type": "function",
                "function": {"name": "ask_user", "arguments": "{}"}
            }]
        }),
    ];
    assert_eq!(
        find_suspended_tool_id(&messages),
        Some("call_chat_abc".to_string()),
    );
}

/// Unit test for `find_suspended_tool_id` with Anthropic format.
#[test]
fn find_suspended_tool_id_anthropic_format() {
    use super::super::client::find_suspended_tool_id;

    let messages = vec![
        json!({"role": "user", "content": "test"}),
        json!({
            "role": "assistant",
            "content": [
                {"type": "tool_use", "id": "toolu_abc", "name": "ask_user", "input": {}}
            ]
        }),
    ];
    assert_eq!(
        find_suspended_tool_id(&messages),
        Some("toolu_abc".to_string()),
    );
}

/// Unit test: `find_suspended_tool_id` finds `file_change` (not just `ask_user`).
/// This is the builder-pipeline regression — the suspended tool is `file_change`,
/// so the old name-based search returned None and fell back to "ask_user_0".
#[test]
fn find_suspended_tool_id_finds_file_change() {
    use super::super::client::find_suspended_tool_id;

    // Simulate: one search_files call (matched) followed by a file_change (unmatched).
    let messages = vec![
        json!({"role": "user", "content": "test"}),
        json!({
            "role": "assistant",
            "content": [
                {"type": "tool_use", "id": "toolu_search", "name": "search_files", "input": {}},
                {"type": "tool_use", "id": "toolu_propose", "name": "file_change", "input": {}}
            ]
        }),
        json!({
            "role": "user",
            "content": [
                {"type": "tool_result", "tool_use_id": "toolu_search", "content": "found 3 files"}
            ]
        }),
    ];
    assert_eq!(
        find_suspended_tool_id(&messages),
        Some("toolu_propose".to_string()),
        "must return file_change id, not None",
    );
}

/// Regression test: when the LLM calls multiple `file_change` tools in a
/// single batch (e.g. one per view file), the tool loop suspends on the FIRST
/// one.  `find_suspended_tool_id` must return the FIRST unmatched tool_use ID,
/// not the last — otherwise the resumed request has earlier tool_uses without
/// results and Anthropic rejects with
/// "tool_use ids were found without tool_result blocks immediately after".
#[test]
fn find_suspended_tool_id_batched_file_change_returns_first() {
    use super::super::client::find_suspended_tool_id;

    // All three file_change calls are in one assistant turn; none have
    // results yet (the first one suspended before any results were flushed).
    let messages = vec![
        json!({"role": "user", "content": "build the semantic model"}),
        json!({
            "role": "assistant",
            "content": [
                {"type": "tool_use", "id": "toolu_pc1", "name": "file_change", "input": {"file_path": "semantics/view1.view.yml"}},
                {"type": "tool_use", "id": "toolu_pc2", "name": "file_change", "input": {"file_path": "semantics/view2.view.yml"}},
                {"type": "tool_use", "id": "toolu_pc3", "name": "file_change", "input": {"file_path": "semantics/view3.view.yml"}}
            ]
        }),
    ];
    assert_eq!(
        find_suspended_tool_id(&messages),
        Some("toolu_pc1".to_string()),
        "must return the FIRST file_change id (the one that actually suspended)",
    );
}

/// Regression test: `build_resume_messages` must produce a `tool_result` for
/// every unmatched `tool_use` ID in the batch, not just the first.
/// Validates that the resulting messages satisfy Anthropic's constraint that
/// all `tool_use` IDs have matching `tool_result` blocks.
#[test]
fn build_resume_messages_batched_file_change_all_ids_resolved() {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let client =
        LlmClient::with_provider(AnthropicMockProvider::new(vec![], Arc::clone(&captured)));

    let prior = vec![
        json!({"role": "user", "content": "build the semantic model"}),
        json!({
            "role": "assistant",
            "content": [
                {"type": "tool_use", "id": "toolu_pc1", "name": "file_change", "input": {"file_path": "v1.view.yml"}},
                {"type": "tool_use", "id": "toolu_pc2", "name": "file_change", "input": {"file_path": "v2.view.yml"}},
                {"type": "tool_use", "id": "toolu_pc3", "name": "file_change", "input": {"file_path": "v3.view.yml"}}
            ]
        }),
    ];

    let msgs = client.build_resume_messages(&prior, "", &[], "accepted");

    validate_anthropic_messages(&msgs)
        .expect("all three tool_use ids must have matching tool_results");

    let last = msgs.last().unwrap();
    let results: Vec<&str> = last["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["type"] == "tool_result")
        .map(|b| b["tool_use_id"].as_str().unwrap())
        .collect();
    assert_eq!(
        results,
        ["toolu_pc1", "toolu_pc2", "toolu_pc3"],
        "all three tool_use ids must appear in the tool_results"
    );
}
