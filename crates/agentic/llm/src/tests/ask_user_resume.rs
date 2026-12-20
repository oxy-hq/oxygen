use super::*;

// ── ask_user suspension / resume context-loss tests ──────────────────────

/// Verify the basic suspension path: when a tool executor returns
/// `ToolError::Suspended`, `run_with_tools` must propagate it as
/// `LlmError::Suspended` with the original prompt and suggestions.
#[tokio::test]
async fn ask_user_suspension_propagates_error() {
    let provider = MockProvider::new(vec![
        // Round 1: LLM immediately calls ask_user
        vec![
            Ok(Chunk::ToolCall(ToolCallChunk {
                id: "ask1".into(),
                name: "ask_user".into(),
                input: json!({"prompt": "Which metric?", "suggestions": ["Revenue", "Users"]}),
                provider_data: None,
            })),
            Ok(Chunk::Done(Usage {
                input_tokens: 10,
                output_tokens: 5,
                ..Default::default()
            })),
        ],
    ]);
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
                        Ok(Box::new(json!({"ok": true})) as Box<dyn ToolOutput>)
                    }
                })
            },
            &None,
            ToolLoopConfig {
                max_tool_rounds: 5,
                state: "specifying".into(),
                thinking: ThinkingConfig::Disabled,
                response_schema: None,
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await;

    match result {
        Err(LlmError::Suspended {
            prompt,
            suggestions,
            ..
        }) => {
            assert_eq!(prompt, "Which metric?");
            assert_eq!(suggestions, vec!["Revenue", "Users"]);
        }
        other => panic!("expected LlmError::Suspended, got: {other:?}"),
    }
}

/// Regression test for the context-loss bug:
///
/// When the LLM runs multiple tool rounds **before** calling `ask_user`,
/// `build_resume_messages` must include those prior rounds so the LLM
/// has its full tool-call history on resume.
///
/// Scenario:
///   Round 1 → LLM calls `dry_run`, gets result.
///   Round 2 → LLM calls `ask_user` → suspends.
///   Resume  → `build_resume_messages` is called.
///
/// Expected: resume messages = [user, asst(dry_run), result(dry_run),
///                               asst(ask_user), result(answer)] — 5 messages.
/// Actual (bug): only [user, asst(ask_user), result(answer)] — 3 messages.
/// The prior `dry_run` exchange is silently dropped.
#[tokio::test]
async fn ask_user_suspension_after_tool_rounds_preserves_prior_context() {
    let captured = Arc::new(Mutex::new(Vec::<Vec<Value>>::new()));
    let provider = AnthropicMockProvider::new(
        vec![
            // Round 1: LLM calls a real tool
            vec![
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "tc1".into(),
                    name: "dry_run".into(),
                    input: json!({"sql": "SELECT revenue FROM sales"}),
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
                    id: "ask1".into(),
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
                        // dry_run succeeds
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
                state: "specifying".into(),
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

    // Build resume messages as the orchestrator would, passing back the
    // prior tool-round context returned with the suspension.
    let resume_msgs =
        client.build_resume_messages(&prior_messages, &prompt, &suggestions, "Last month");

    // With the fix, resume_msgs must have 5 messages:
    //   [user, asst(dry_run), result(dry_run), asst(ask_user), result(answer)]
    assert_eq!(
        resume_msgs.len(),
        5,
        "resume messages must include prior tool rounds; \
         got {} messages but expected 5 (user + dry_run round + ask_user round).",
        resume_msgs.len(),
    );
}

/// Complementary check: when `ask_user` is the **first and only** tool call
/// (no prior rounds), `build_resume_messages` should produce exactly 3
/// messages and the round-trip should be structurally valid.
#[tokio::test]
async fn ask_user_as_first_tool_call_resume_has_three_messages() {
    let captured = Arc::new(Mutex::new(Vec::<Vec<Value>>::new()));
    let provider = AnthropicMockProvider::new(
        vec![
            // Only round: LLM immediately calls ask_user
            vec![
                Ok(Chunk::ToolCall(ToolCallChunk {
                    id: "ask1".into(),
                    name: "ask_user".into(),
                    input: json!({"prompt": "Which metric?", "suggestions": ["Revenue", "Users"]}),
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
                        Ok(Box::new(json!({"ok": true})) as Box<dyn ToolOutput>)
                    }
                })
            },
            &None,
            ToolLoopConfig {
                max_tool_rounds: 5,
                state: "specifying".into(),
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

    // When ask_user is the very first tool call, prior_messages = [user, asst(ask_user)],
    // so resume = [user, asst(ask_user), tool_result(answer)] = 3 messages.
    assert_eq!(resume_msgs.len(), 3);
    validate_anthropic_messages(&resume_msgs)
        .expect("resume messages should satisfy Anthropic tool-use constraints");
}

/// Regression guard for the pre-ground ambiguity resume bug.
///
/// When triage detects an ambiguous question it suspends **before** calling
/// the LLM for the ground phase, storing `stage_data: {}` (no
/// `conversation_history`).  Before the fix, `ground_impl` called
/// `build_resume_messages(&[], ...)` on resume, which produced a lone
/// `tool_result` block referencing the hardcoded fallback id `"ask_user_0"`.
/// Because no `tool_use` with that id exists in any prior assistant message,
/// Anthropic rejected it with:
///
///   "unexpected `tool_use_id` found in `tool_result` blocks: ask_user_0.
///    Each `tool_result` block must have a corresponding `tool_use` block
///    in the previous message."
///
/// This test pins the broken behaviour so we know the empty-prior path
/// is structurally invalid and must not be used.  The fix instead passes the
/// user's answer through the user prompt (`InitialMessages::User`) when
/// `conversation_history` is absent from `stage_data`.
#[test]
fn build_resume_messages_with_empty_prior_fails_anthropic_validation() {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let client =
        LlmClient::with_provider(AnthropicMockProvider::new(vec![], Arc::clone(&captured)));

    // Simulate what the old code did: call build_resume_messages with the
    // empty prior list that comes from stage_data["conversation_history"]
    // when the suspension was a pre-ground ambiguity (stage_data = {}).
    let msgs = client.build_resume_messages(&[], "Which metric?", &[], "Revenue");

    // The result contains a user message with a tool_result block whose
    // tool_use_id is "ask_user_0" (the fallback), but no assistant message
    // with a matching tool_use block precedes it.  Anthropic rejects this.
    assert!(
        validate_anthropic_messages(&msgs).is_err(),
        "empty prior_messages must produce a dangling tool_result that fails \
         Anthropic validation — this is exactly the scenario `ground_impl` must \
         not trigger on the pre-ground ambiguity resume path.\n\
         messages = {msgs:#?}"
    );
}

/// Validates that `build_resume_messages` with a well-formed prior
/// (containing an assistant message with a `tool_use` block for `ask_user`)
/// produces messages that pass Anthropic validation.
///
/// This is the positive counterpart to
/// `build_resume_messages_with_empty_prior_fails_anthropic_validation`.
#[test]
fn build_resume_messages_with_valid_prior_passes_anthropic_validation() {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let client =
        LlmClient::with_provider(AnthropicMockProvider::new(vec![], Arc::clone(&captured)));

    // Simulate a prior conversation where the LLM called ask_user:
    //   [user(question), assistant(ask_user tool_use)]
    let prior = vec![
        json!({
            "role": "user",
            "content": "What is the revenue?"
        }),
        json!({
            "role": "assistant",
            "content": [
                {
                    "type": "tool_use",
                    "id": "toolu_ask123",
                    "name": "ask_user",
                    "input": {
                        "prompt": "Which metric?",
                        "suggestions": ["Revenue", "Users"]
                    }
                }
            ]
        }),
    ];

    let msgs =
        client.build_resume_messages(&prior, "Which metric?", &["Revenue".into()], "Revenue");

    // Should produce 3 messages: [user, asst(ask_user), user(tool_result)]
    assert_eq!(msgs.len(), 3, "expected 3 messages, got {}", msgs.len());
    validate_anthropic_messages(&msgs).expect(
        "build_resume_messages with a valid prior should produce messages that \
         satisfy Anthropic tool-use constraints",
    );
}

/// Verifies that `find_suspended_tool_id` returns `None` for an empty message list,
/// confirming the caller MUST handle the empty-prior case separately rather
/// than relying on the `"ask_user_0"` fallback in `build_resume_messages`.
#[test]
fn find_ask_user_id_returns_none_for_empty_messages() {
    use super::super::client::find_suspended_tool_id;
    assert!(
        find_suspended_tool_id(&[]).is_none(),
        "find_suspended_tool_id should return None for empty messages"
    );
}
