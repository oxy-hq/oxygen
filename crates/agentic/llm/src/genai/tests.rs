//! `genai`'s span tests: what an inference span records, under a capturing
//! subscriber.

use super::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::{Layer, Registry};

/// Captures every field recorded on every span, keyed by span name.
#[derive(Default, Clone)]
struct Capture(Arc<Mutex<HashMap<String, HashMap<String, String>>>>);

struct Collect<'a>(&'a mut HashMap<String, String>);
impl Visit for Collect<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0
            .insert(field.name().to_string(), format!("{value:?}"));
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_string(), value.to_string());
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().to_string(), value.to_string());
    }
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.0.insert(field.name().to_string(), value.to_string());
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        self.0.insert(field.name().to_string(), value.to_string());
    }
}

impl<S: tracing::Subscriber> Layer<S> for Capture {
    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        _id: &tracing::span::Id,
        _ctx: Context<'_, S>,
    ) {
        let mut all = self.0.lock().unwrap();
        let fields = all.entry(attrs.metadata().name().to_string()).or_default();
        attrs.record(&mut Collect(fields));
    }
    fn on_record(
        &self,
        _id: &tracing::span::Id,
        values: &tracing::span::Record<'_>,
        _ctx: Context<'_, S>,
    ) {
        let mut all = self.0.lock().unwrap();
        let fields = all.entry("llm_round".to_string()).or_default();
        values.record(&mut Collect(fields));
    }
}

struct FakeProvider;
#[async_trait::async_trait]
impl LlmProvider for FakeProvider {
    async fn stream(
        &self,
        _: &str,
        _: &str,
        _: &[serde_json::Value],
        _: &[agentic_core::tools::ToolDef],
        _: &crate::ThinkingConfig,
        _: Option<&crate::ResponseSchema>,
        _: Option<u32>,
    ) -> Result<ChunkStream, LlmError> {
        // bca: suppress(nargs) -- the LlmProvider trait fixes this signature
        unreachable!()
    }
    fn assistant_message(&self, _: &[crate::ContentBlock]) -> serde_json::Value {
        unreachable!()
    }
    fn tool_result_messages(&self, _: &[(String, String, bool)]) -> Vec<serde_json::Value> {
        unreachable!()
    }
    fn model_name(&self) -> &str {
        "claude-sonnet-4-6"
    }
    fn provider_name(&self) -> &str {
        "anthropic"
    }
    fn endpoint(&self) -> Option<&str> {
        Some("https://api.anthropic.com/v1")
    }
}

fn chunks(items: Vec<Result<Chunk, LlmError>>) -> ChunkStream {
    Box::pin(tokio_stream::iter(items))
}

#[tokio::test]
async fn a_round_records_the_semconv_attributes_and_usage() {
    let cap = Capture::default();
    let subscriber = Registry::default().with(cap.clone());
    let _guard = tracing::subscriber::set_default(subscriber);

    let ctx = GenAiContext {
        conversation_id: Some("thread-1".into()),
        agent_name: Some("sales".into()),
        org_id: Some("org-1".into()),
        ..Default::default()
    };
    let req = InferenceRequest {
        system: "be brief",
        messages: &[],
        max_tokens: Some(512),
        tool_count: 3,
        structured_output: true,
        state: Some("solving"),
        round: Some(2),
    };
    let span = inference_span(&FakeProvider, &ctx, &req);
    let usage = Usage {
        input_tokens: 120,
        output_tokens: 30,
        cache_creation_input_tokens: 5,
        cache_read_input_tokens: 100,
        stop_reason: StopReason::ToolUse,
        advisor: Default::default(),
    };
    let started = Instant::now() - std::time::Duration::from_millis(250);
    let s = observe(
        span,
        started,
        chunks(vec![Ok(Chunk::Text("hi".into())), Ok(Chunk::Done(usage))]),
        TraceRedaction::default(),
    );
    use tokio_stream::StreamExt as _;
    let n = s.collect::<Vec<_>>().await.len();
    assert_eq!(n, 2, "chunks pass through untouched");

    let all = cap.0.lock().unwrap();
    let f = &all["llm_round"];
    assert_eq!(f["otel.name"], "chat claude-sonnet-4-6");
    assert_eq!(f["gen_ai.operation.name"], "chat");
    assert_eq!(f["gen_ai.provider.name"], "anthropic");
    assert_eq!(f["gen_ai.request.model"], "claude-sonnet-4-6");
    assert_eq!(f["gen_ai.request.max_tokens"], "512");
    assert_eq!(f["gen_ai.request.stream"], "true");
    assert_eq!(f["gen_ai.output.type"], "json");
    assert_eq!(f["gen_ai.conversation.id"], "thread-1");
    assert_eq!(f["gen_ai.agent.name"], "sales");
    assert_eq!(f["oxy.org_id"], "org-1");
    assert!(
        !f.contains_key("oxy.project_id"),
        "absent context is not recorded"
    );
    assert_eq!(f["server.address"], "api.anthropic.com");
    assert_eq!(f["server.port"], "443");
    assert_eq!(f["llm.state"], "solving");
    assert_eq!(f["llm.round"], "2");
    assert_eq!(f["gen_ai.usage.input_tokens"], "120");
    assert_eq!(f["gen_ai.usage.output_tokens"], "30");
    assert_eq!(f["gen_ai.usage.cache_read.input_tokens"], "100");
    assert_eq!(f["gen_ai.usage.cache_write.input_tokens"], "5");
    assert_eq!(f["gen_ai.response.finish_reasons"], "[\"tool_calls\"]");
    let ttfc: f64 = f["gen_ai.response.time_to_first_chunk"].parse().unwrap();
    assert!(ttfc >= 0.25, "measured from before the request: {ttfc}");
    assert!(!f.contains_key("error.type"));
    // The product layer's vocabulary rides on the same span.
    assert_eq!(f["oxy.name"], "llm.call");
    assert_eq!(f["oxy.span_type"], "llm");
    // Content is always captured.
    assert_eq!(f["gen_ai.system_instructions"], "be brief");
    assert_eq!(f["gen_ai.input.messages"], "[]");
    let out: serde_json::Value = serde_json::from_str(&f["gen_ai.output.messages"]).unwrap();
    assert_eq!(out[0]["parts"][0]["content"], "hi");
}

#[tokio::test]
async fn a_failed_stream_records_the_error_class_and_the_message() {
    let cap = Capture::default();
    let subscriber = Registry::default().with(cap.clone());
    let _guard = tracing::subscriber::set_default(subscriber);
    let req = InferenceRequest {
        system: "",
        messages: &[],
        max_tokens: None,
        tool_count: 0,
        structured_output: false,
        state: None,
        round: None,
    };
    let span = inference_span(&FakeProvider, &GenAiContext::default(), &req);
    let mut s = observe(
        span,
        Instant::now(),
        chunks(vec![Err(LlmError::RateLimit {
            message: "secret-tenant-detail".into(),
            retry_after: None,
        })]),
        TraceRedaction::default(),
    );
    use tokio_stream::StreamExt as _;
    while s.next().await.is_some() {}
    let all = cap.0.lock().unwrap();
    let f = &all["llm_round"];
    assert_eq!(f["error.type"], "rate_limit");
    assert_eq!(f["otel.status_code"], "ERROR");
    assert!(!f.contains_key("gen_ai.request.max_tokens"));
    assert!(!f.contains_key("gen_ai.output.type"));
    assert!(
        f["oxy.error.message"].contains("secret-tenant-detail"),
        "the provider's message is what makes a failed call debuggable: {f:?}"
    );
}

#[test]
fn provider_name_maps_well_known_hosts_and_keeps_the_default_for_gateways() {
    assert_eq!(
        provider_name_for_host("myres.openai.azure.com", "openai"),
        "azure.ai.openai"
    );
    assert_eq!(
        provider_name_for_host("api.openai.com", "openai_compat"),
        "openai"
    );
    assert_eq!(
        provider_name_for_host("API.ANTHROPIC.COM", "custom"),
        "anthropic"
    );
    assert_eq!(
        provider_name_for_host("gw.example.internal", "openai"),
        "openai"
    );
    assert_eq!(
        provider_name_for_host("localhost", "openai_compat"),
        "openai_compat"
    );
}

#[test]
fn server_endpoint_uses_the_scheme_default_port() {
    assert_eq!(
        server_endpoint("https://api.openai.com/v1"),
        Some(("api.openai.com".into(), 443))
    );
    assert_eq!(
        server_endpoint("http://localhost:11434/v1"),
        Some(("localhost".into(), 11434))
    );
    assert_eq!(server_endpoint("not a url"), None);
}

#[test]
fn finish_reasons_and_error_types_are_low_cardinality() {
    assert_eq!(finish_reasons_json(&StopReason::EndTurn), "[\"stop\"]");
    assert_eq!(finish_reasons_json(&StopReason::MaxTokens), "[\"length\"]");
    assert_eq!(error_type(&LlmError::Auth("k".into())), "auth");
    assert_eq!(error_type(&LlmError::Parse("x".into())), "parse");
}

#[test]
fn truncation_marks_the_cut_and_respects_char_boundaries() {
    let s = "é".repeat(CONTENT_MAX_BYTES); // 2 bytes each
    let t = truncated(&s);
    assert!(t.ends_with(&format!("… ({} bytes)", s.len())));
    assert!(t.len() < s.len());
    assert_eq!(truncated("short"), "short");
}

/// Drive `observe` over `items` under a capturing subscriber and return
/// the `llm_round` span's recorded fields — what HyperDX would receive.
async fn recorded_output(items: Vec<Result<Chunk, LlmError>>) -> HashMap<String, String> {
    let cap = Capture::default();
    let subscriber = Registry::default().with(cap.clone());
    let _guard = tracing::subscriber::set_default(subscriber);
    let req = InferenceRequest {
        system: "",
        messages: &[],
        max_tokens: None,
        tool_count: 0,
        structured_output: false,
        state: None,
        round: None,
    };
    let span = inference_span(&FakeProvider, &GenAiContext::default(), &req);
    let mut s = observe(
        span,
        Instant::now(),
        chunks(items),
        TraceRedaction::default(),
    );
    use tokio_stream::StreamExt as _;
    while s.next().await.is_some() {}
    let all = cap.0.lock().unwrap();
    all["llm_round"].clone()
}

#[tokio::test]
async fn a_long_response_records_its_true_size_where_no_cut_can_remove_it() {
    let chunk = "é".repeat(1024); // 2 bytes per char
    let items: Vec<_> = (0..200).map(|_| Ok(Chunk::Text(chunk.clone()))).collect();
    let f = recorded_output(items).await;
    let total = 200 * chunk.len();
    assert_eq!(f["oxy.gen_ai.output.bytes"], total.to_string());
    let messages = &f["gen_ai.output.messages"];
    assert!(
        messages.ends_with(&format!(
            "… (cut at {CONTENT_MAX_BYTES} bytes; response text was {total} bytes)"
        )),
        "the recorded attribute names the response size, not the envelope's: {}",
        &messages[messages.len().saturating_sub(120)..]
    );
    assert!(messages.len() < CONTENT_MAX_BYTES + 128);
    assert!(!f.contains_key("oxy.gen_ai.output.tool_calls_dropped"));
}

#[tokio::test]
async fn tool_calls_past_the_budget_are_counted_on_the_span_and_the_rest_stays_valid_json() {
    let big = ToolCallChunk {
        id: "t".into(),
        name: "run_sql".into(),
        input: serde_json::json!({ "sql": "x".repeat(CONTENT_MAX_BYTES / 2) }),
        provider_data: None,
    };
    let items = (0..3).map(|_| Ok(Chunk::ToolCall(big.clone()))).collect();
    let f = recorded_output(items).await;
    assert_eq!(f["oxy.gen_ai.output.tool_calls_dropped"], "2");
    let v: serde_json::Value = serde_json::from_str(&f["gen_ai.output.messages"])
        .expect("what was kept fits, so the attribute is still JSON");
    assert_eq!(v[0]["parts"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_short_response_is_recorded_whole() {
    let f = recorded_output(vec![Ok(Chunk::Text("hello".into()))]).await;
    assert_eq!(f["oxy.gen_ai.output.bytes"], "5");
    let v: serde_json::Value = serde_json::from_str(&f["gen_ai.output.messages"]).unwrap();
    assert_eq!(v[0]["parts"][0]["content"], "hello");
}

#[test]
fn output_messages_carry_tool_calls_with_their_arguments() {
    let call = ToolCallChunk {
        id: "tu_1".into(),
        name: "run_sql".into(),
        input: serde_json::json!({"sql": "select count(*) from orders"}),
        provider_data: None,
    };
    let out = output_messages("hello", &[call]);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v[0]["role"], "assistant");
    assert_eq!(v[0]["parts"][0]["content"], "hello");
    assert_eq!(v[0]["parts"][1]["id"], "tu_1");
    assert_eq!(v[0]["parts"][1]["name"], "run_sql");
    assert_eq!(
        v[0]["parts"][1]["arguments"]["sql"],
        "select count(*) from orders"
    );
}
/// A redacted request: the span records the marker in place of the
/// private text and of `remember`'s arguments, in the system prompt, the
/// input history and the response. What the model is sent is the
/// caller's business; the span only ever sees its own copy.
#[tokio::test]
async fn a_redacted_round_records_no_private_text() {
    let cap = Capture::default();
    let subscriber = Registry::default().with(cap.clone());
    let _guard = tracing::subscriber::set_default(subscriber);
    let ctx = GenAiContext::default();
    ctx.redact.omit_text(
        "- [n1] the fiscal year starts in April\n",
        "[memory notes omitted: 1]",
    );
    ctx.redact.omit_tool_args("remember");
    let system = "Answer from data.\n\n- [n1] the fiscal year starts in April\n";
    let messages = vec![serde_json::json!({"role": "assistant", "content": [
        {"type": "tool_use", "id": "a", "name": "remember", "input": {"text": "April again"}}
    ]})];
    let req = InferenceRequest {
        system,
        messages: &messages,
        max_tokens: None,
        tool_count: 0,
        structured_output: false,
        state: None,
        round: None,
    };
    let span = inference_span(&FakeProvider, &ctx, &req);
    let call = ToolCallChunk {
        id: "b".into(),
        name: "remember".into(),
        input: serde_json::json!({"text": "April for sure"}),
        provider_data: None,
    };
    let mut s = observe(
        span,
        Instant::now(),
        chunks(vec![Ok(Chunk::ToolCall(call))]),
        ctx.redact.clone(),
    );
    use tokio_stream::StreamExt as _;
    while s.next().await.is_some() {}
    let all = cap.0.lock().unwrap();
    let f = &all["llm_round"];
    assert_eq!(
        f["gen_ai.system_instructions"],
        "Answer from data.\n\n[memory notes omitted: 1]"
    );
    for key in ["gen_ai.input.messages", "gen_ai.output.messages"] {
        assert!(!f[key].contains("April"), "{key}: {}", f[key]);
        assert!(f[key].contains(OMITTED_ARGUMENTS), "{key}: {}", f[key]);
    }
}
