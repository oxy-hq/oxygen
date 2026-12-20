use super::*;

// ── Batched tool call + ask_user suspension test ─────────────────────────

/// Regression test: when the model calls multiple tools in one batch and
/// one of them is `ask_user`, the results of already-executed tools must
/// be flushed to `prior_messages` before the suspension early-return.
///
/// Without this fix, `prior_messages` contains:
///   [user, asst([dry_run, ask_user])]
/// but no `function_call_output` for `dry_run`, causing OpenAI to reject
/// the next API call with "No tool output found for function call".
#[tokio::test]
async fn openai_batched_tools_with_ask_user_flushes_prior_results() {
    let captured = Arc::new(Mutex::new(Vec::<Vec<Value>>::new()));
    let provider = OpenAiMockProvider::new(
        vec![
            // Single round: model calls both dry_run AND ask_user in one batch
            vec![
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "call_dry".into(),
                    name: "dry_run".into(),
                    input: json!({"sql": "SELECT 1"}),
                    provider_data: None,
                })),
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "call_ask".into(),
                    name: "ask_user".into(),
                    input: json!({"prompt": "Which date?", "suggestions": ["Today", "Yesterday"]}),
                    provider_data: None,
                })),
                Ok(Chunk::Done(Usage {
                    input_tokens: 10,
                    output_tokens: 5,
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
    assert_eq!(prompt, "Which date?");

    // Before fix: prior_messages = [user, asst([dry_run, ask_user])]
    //   → no function_call_output for dry_run → OpenAI rejects
    //
    // After fix: prior_messages = [user, asst([dry_run, ask_user]), function_call_output(dry_run)]
    //   → dry_run has its output → build_resume_messages adds ask_user output → valid

    let resume_msgs = client.build_resume_messages(&prior_messages, &prompt, &suggestions, "Today");

    // Validate every function_call has a matching function_call_output.
    validate_openai_messages(&resume_msgs).expect(
        "resume messages must have matching function_call_output for ALL \
         function_calls, including those executed before ask_user in the batch",
    );

    // The last message should be the ask_user answer.
    let last = resume_msgs.last().unwrap();
    assert_eq!(last["call_id"].as_str(), Some("call_ask"));
    assert_eq!(last["output"].as_str(), Some("Today"));
}

/// Same bug but with Anthropic format — validates that already-executed tool
/// results are flushed before suspension.
#[tokio::test]
async fn anthropic_batched_tools_with_ask_user_flushes_prior_results() {
    let captured = Arc::new(Mutex::new(Vec::<Vec<Value>>::new()));
    let provider = AnthropicMockProvider::new(
        vec![
            // Single round: model calls both dry_run AND ask_user in one batch
            vec![
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "tc_dry".into(),
                    name: "dry_run".into(),
                    input: json!({"sql": "SELECT 1"}),
                    provider_data: None,
                })),
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "tc_ask".into(),
                    name: "ask_user".into(),
                    input: json!({"prompt": "Which date?", "suggestions": ["Today", "Yesterday"]}),
                    provider_data: None,
                })),
                Ok(Chunk::Done(Usage {
                    input_tokens: 10,
                    output_tokens: 5,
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

    let resume_msgs = client.build_resume_messages(&prior_messages, &prompt, &suggestions, "Today");

    validate_anthropic_messages(&resume_msgs).expect(
        "resume messages must have matching tool_result for ALL tool_use blocks, \
         including those executed before ask_user in the batch",
    );
}
