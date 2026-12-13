use std::pin::Pin;
use std::sync::{Arc, Mutex};

use agentic_core::llm::{
    Chunk, ContentBlock, LlmCallUsage, LlmProvider, LlmRecordError, LlmRefusal, ResponseSchema,
    ThinkingConfig, ToolCallChunk, Usage,
};
use futures::Stream;
use serde_json::json;

use super::*;

/// A gate that writes down what it was asked and refuses when told to.
#[derive(Default)]
struct FakeGate {
    refuse: Option<LlmRefusal>,
    admitted: Mutex<Vec<LlmCaller>>,
    recorded: Mutex<Vec<(LlmCaller, LlmCallUsage)>>,
}

#[async_trait::async_trait]
impl LlmCallGate for FakeGate {
    async fn admit(&self, caller: &LlmCaller) -> Result<(), LlmRefusal> {
        self.admitted.lock().unwrap().push(caller.clone());
        match &self.refuse {
            Some(refusal) => Err(refusal.clone()),
            None => Ok(()),
        }
    }

    async fn record(&self, caller: &LlmCaller, usage: &LlmCallUsage) -> Result<(), LlmRecordError> {
        self.recorded
            .lock()
            .unwrap()
            .push((caller.clone(), usage.clone()));
        Ok(())
    }
}

/// A gate for a test that only needs the route mounted.
pub(crate) fn gate() -> Arc<dyn LlmCallGate> {
    Arc::new(FakeGate::default())
}

/// Answers every turn with a line of text, one tool call and its usage, and
/// writes down the token cap of each request.
#[derive(Default)]
struct Provider {
    caps: Arc<Mutex<Vec<Option<u32>>>>,
}

#[async_trait::async_trait]
impl LlmProvider for Provider {
    async fn stream(
        &self,
        _: &str,
        _: &str,
        _: &[Value],
        _: &[ToolDef],
        _: &ThinkingConfig,
        _: Option<&ResponseSchema>,
        max_tokens: Option<u32>,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<Chunk, LlmError>> + Send>>, LlmError> {
        // bca: suppress(nargs) -- the LlmProvider trait fixes this signature
        self.caps.lock().unwrap().push(max_tokens);
        let call = ToolCallChunk {
            id: "t1".into(),
            name: "open_panel".into(),
            input: json!({ "panel": "sales" }),
            provider_data: None,
        };
        let usage = Usage {
            input_tokens: 11,
            output_tokens: 7,
            ..Default::default()
        };
        Ok(Box::pin(futures::stream::iter(vec![
            Ok(Chunk::Text("on it".into())),
            Ok(Chunk::ToolCall(call)),
            Ok(Chunk::Done(usage)),
        ])))
    }
    fn assistant_message(&self, _: &[ContentBlock]) -> Value {
        unreachable!()
    }
    fn tool_result_messages(&self, _: &[(String, String, bool)]) -> Vec<Value> {
        unreachable!()
    }
    fn model_name(&self) -> &str {
        "pinned-model"
    }
}

fn request(max_tokens: u32) -> LlmProxyRequest {
    serde_json::from_value(json!({
        "system": "be brief",
        "messages": [{ "role": "user", "content": "show sales" }],
        "max_tokens": max_tokens,
    }))
    .unwrap()
}

fn workspace() -> Uuid {
    Uuid::from_u128(42)
}

fn this_surface() -> LlmCaller {
    LlmCaller {
        workspace_id: workspace(),
        source: LlmCallSource::Surface("world_model_proxy"),
    }
}

#[tokio::test]
async fn a_turn_passes_the_gate_as_this_surface_and_is_recorded_with_its_tokens() {
    let gate = Arc::new(FakeGate::default());
    let client = LlmClient::with_provider(Provider::default());
    let out = gated_turn(client, workspace(), gate.clone(), &request(100))
        .await
        .unwrap();
    assert_eq!(
        out,
        json!({
            "content": [
                { "type": "text", "text": "on it" },
                { "type": "tool_use", "id": "t1", "name": "open_panel", "input": { "panel": "sales" } },
            ],
            "stop_reason": "tool_use",
            "usage": { "input_tokens": 11, "output_tokens": 7 },
        })
    );
    assert_eq!(*gate.admitted.lock().unwrap(), vec![this_surface()]);
    let recorded = gate.recorded.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].0, this_surface());
    assert_eq!(recorded[0].1.model, "pinned-model");
    assert!(!recorded[0].1.failed);
    assert_eq!(
        (recorded[0].1.input_tokens, recorded[0].1.output_tokens),
        (11, 7)
    );
}

#[tokio::test]
async fn the_spans_of_a_turn_name_this_surface_and_the_workspace() {
    let client = metered(
        LlmClient::with_provider(Provider::default()),
        workspace(),
        gate(),
    );
    let genai = client.genai_context();
    assert_eq!(genai.agent_name.as_deref(), Some("world_model_proxy"));
    assert_eq!(
        genai.workspace_id.as_deref(),
        Some(workspace().to_string().as_str())
    );
}

#[tokio::test]
async fn a_refused_turn_is_a_503_and_the_provider_is_not_asked() {
    let gate = Arc::new(FakeGate {
        refuse: Some(LlmRefusal::Paused),
        ..FakeGate::default()
    });
    let provider = Provider::default();
    let caps = provider.caps.clone();
    let client = LlmClient::with_provider(provider);
    let (status, _) = gated_turn(client, workspace(), gate.clone(), &request(100))
        .await
        .unwrap_err();
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(caps.lock().unwrap().is_empty(), "no request left");
    assert!(gate.recorded.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_token_cap_is_clamped_before_the_provider_sees_it() {
    let provider = Provider::default();
    let caps = provider.caps.clone();
    let client = LlmClient::with_provider(provider);
    for asked in [0, 100, 1_000_000] {
        one_turn(&client, &request(asked), &[]).await.unwrap();
    }
    assert_eq!(
        *caps.lock().unwrap(),
        vec![Some(1), Some(100), Some(PROXY_MAX_TOKENS_CAP)]
    );
}

#[test]
fn a_provider_failure_is_a_502() {
    let (status, message) = refusal(LlmError::Auth("bad key".into()));
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(message.starts_with("LLM provider error: "), "{message}");
}

#[test]
fn text_alone_ends_the_turn_and_no_usage_is_null() {
    let out = messages_response(TurnAnswer {
        text: "hello".into(),
        tool_calls: Vec::new(),
        usage: None,
    });
    assert_eq!(
        out,
        json!({
            "content": [{ "type": "text", "text": "hello" }],
            "stop_reason": "end_turn",
            "usage": null,
        })
    );
}
