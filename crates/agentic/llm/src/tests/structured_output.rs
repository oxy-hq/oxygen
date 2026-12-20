use super::*;

// ── Test 9: Structured output — Anthropic tool-intercept path ─────────────
//
// When `response_schema` is set and the model emits a ToolCall whose name
// matches the schema name, `run_with_tools` must:
//   • NOT execute the schema tool (it is the response, not an action),
//   • return immediately with `structured_response` populated,
//   • set `text` to the JSON serialisation of the tool input.

#[tokio::test]
async fn structured_response_anthropic_schema_tool_intercepted() {
    let schema_input = json!({
        "question_type": "Trend",
        "metrics": ["revenue"],
        "dimensions": ["month"],
        "filters": []
    });

    let provider = MockProvider::new(vec![vec![
        Ok(Chunk::ToolCall(ToolCallChunk {
            id: "tc_schema".into(),
            name: "clarify_response".into(),
            input: schema_input.clone(),
            provider_data: None,
        })),
        Ok(Chunk::Done(Usage {
            input_tokens: 20,
            output_tokens: 30,
            ..Default::default()
        })),
    ]]);

    let client = LlmClient::with_provider(provider);
    let mut tool_executor_called = false;

    let output = client
        .run_with_tools::<(), _>(
            "system",
            "user",
            &[],
            |_: String, _| {
                tool_executor_called = true;
                Box::pin(async { Ok(Box::new(Value::Null) as Box<dyn ToolOutput>) })
            },
            &None,
            ToolLoopConfig {
                state: "clarifying".into(),
                response_schema: Some(ResponseSchema {
                    name: "clarify_response".into(),
                    schema: json!({"type":"object","properties":{}}),
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    // Schema tool call must NOT be executed as a real tool.
    assert!(
        !tool_executor_called,
        "schema tool must not be forwarded to executor"
    );

    // structured_response must contain the raw tool input.
    let sr = output
        .structured_response
        .expect("structured_response should be Some");
    assert_eq!(sr["question_type"], "Trend");
    assert_eq!(sr["metrics"][0], "revenue");

    // text should be JSON-serialised form of the input.
    let reparsed: Value = serde_json::from_str(&output.text).expect("text must be valid JSON");
    assert_eq!(reparsed["question_type"], "Trend");
}

// ── Test 10: Structured output — OpenAI response_format (text) path ───────
//
// When `response_schema` is set and the model returns plain JSON text
// (OpenAI response_format path — no tool calls), `run_with_tools` must
// parse the text and populate `structured_response`.

#[tokio::test]
async fn structured_response_openai_text_path_populates_structured_response() {
    let provider = MockProvider::new(vec![vec![
        Ok(Chunk::Text(
            "{\"sql\":\"SELECT COUNT(*) FROM orders\"}".into(),
        )),
        Ok(Chunk::Done(Usage {
            input_tokens: 10,
            output_tokens: 15,
            ..Default::default()
        })),
    ]]);

    let client = LlmClient::with_provider(provider);

    let output = client
        .run_with_tools::<(), _>(
            "system",
            "user",
            &[],
            |_, _| Box::pin(async { Ok(Box::new(Value::Null) as Box<dyn ToolOutput>) }),
            &None,
            ToolLoopConfig {
                state: "solving".into(),
                response_schema: Some(ResponseSchema {
                    name: "solve_response".into(),
                    schema: json!({"type":"object","properties":{"sql":{"type":"string"}},"required":["sql"]}),
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let sr = output
        .structured_response
        .expect("structured_response should be Some on JSON text path");
    assert_eq!(sr["sql"], "SELECT COUNT(*) FROM orders");
    assert_eq!(output.text, "{\"sql\":\"SELECT COUNT(*) FROM orders\"}");
}

// ── Test 11: Real tools run first, then schema tool terminates the loop ────
//
// The model first calls a real tool, then calls the schema response tool.
// The real tool must be executed; the schema tool must be intercepted.

#[tokio::test]
async fn real_tools_run_then_schema_tool_terminates_loop() {
    let provider = MockProvider::new(vec![
        // Round 1: real tool call
        vec![
            Ok(Chunk::ToolCall(ToolCallChunk {
                id: "tc_real".into(),
                name: "get_column_range".into(),
                input: json!({"dimension": "month"}),
                provider_data: None,
            })),
            Ok(Chunk::Done(Usage::default())),
        ],
        // Round 2: schema response tool call (signals end of loop)
        vec![
            Ok(Chunk::ToolCall(ToolCallChunk {
                id: "tc_schema".into(),
                name: "clarify_response".into(),
                input: json!({"question_type": "Breakdown", "metrics": ["orders"], "dimensions": ["region"], "filters": []}),
                provider_data: None,
            })),
            Ok(Chunk::Done(Usage {
                input_tokens: 30,
                output_tokens: 20,
                ..Default::default()
            })),
        ],
    ]);

    let client = LlmClient::with_provider(provider);
    let mut real_tool_called = false;

    let output = client
        .run_with_tools::<(), _>(
            "system",
            "user",
            &[],
            |name: String, _| {
                let result = if name == "get_column_range" {
                    real_tool_called = true;
                    json!({"min": "2024-01", "max": "2024-12"})
                } else {
                    panic!("unexpected tool call: {name}");
                };
                Box::pin(async move { Ok(Box::new(result) as Box<dyn ToolOutput>) })
            },
            &None,
            ToolLoopConfig {
                max_tool_rounds: 5,
                state: "clarifying".into(),
                thinking: ThinkingConfig::Disabled,
                response_schema: Some(ResponseSchema {
                    name: "clarify_response".into(),
                    schema: json!({"type":"object","properties":{}}),
                }),
                max_tokens_override: None,
                sub_spec_index: None,
                system_date_hint: None,
            },
        )
        .await
        .unwrap();

    assert!(real_tool_called, "the real tool must have been executed");

    let sr = output
        .structured_response
        .expect("structured_response must be Some");
    assert_eq!(sr["question_type"], "Breakdown");
    assert_eq!(sr["dimensions"][0], "region");
}

// ── Test 12: No schema — structured_response is None ─────────────────────

#[tokio::test]
async fn no_response_schema_gives_none_structured_response() {
    let provider = MockProvider::new(vec![vec![
        Ok(Chunk::Text("plain text response".into())),
        Ok(Chunk::Done(Usage::default())),
    ]]);

    let client = LlmClient::with_provider(provider);

    let output = client
        .run_with_tools::<(), _>(
            "system",
            "user",
            &[],
            |_, _| Box::pin(async { Ok(Box::new(Value::Null) as Box<dyn ToolOutput>) }),
            &None,
            ToolLoopConfig {
                state: "interpreting".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    assert!(
        output.structured_response.is_none(),
        "structured_response must be None when no schema is configured"
    );
    assert_eq!(output.text, "plain text response");
}
