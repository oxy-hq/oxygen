use std::sync::Arc;

use agentic_core::llm::{LlmCallUsage, LlmRefusal};
use serde_json::json;

use super::fakes::{Asked, FakeGate, caller};
use crate::client::one_shot::fakes::Scripted;
use crate::genai::ChunkStream;
use crate::images::ImageRequest;
use crate::one_shot::OneShotRequest;
use crate::{
    Chunk, ContentBlock, LlmClient, LlmError, LlmProvider, ResponseSchema, StreamRequest,
    ThinkingConfig, ToolCallChunk, TurnRequest, Usage,
};

fn usage() -> Usage {
    Usage {
        input_tokens: 11,
        output_tokens: 7,
        cache_read_input_tokens: 3,
        cache_creation_input_tokens: 2,
        ..Default::default()
    }
}

fn answered() -> LlmCallUsage {
    LlmCallUsage::answered("fake-model", &usage())
}

fn text(t: &str) -> Result<Chunk, LlmError> {
    Ok(Chunk::Text(t.to_string()))
}

fn done() -> Result<Chunk, LlmError> {
    Ok(Chunk::Done(usage()))
}

fn one_shot() -> OneShotRequest<'static> {
    OneShotRequest {
        system: "s",
        user: "u",
        schema: None,
        max_tokens: None,
        private: true,
    }
}

fn gated(script: Vec<Result<Chunk, LlmError>>, gate: &Arc<FakeGate>) -> LlmClient {
    LlmClient::with_provider(Scripted::new(script)).with_call_gate(gate.clone(), caller())
}

/// What a gate saw of one answered call: asked first, told once.
fn admitted_then_recorded() -> Vec<Asked> {
    vec![Asked::Admit(caller()), Asked::Record(caller(), answered())]
}

#[tokio::test]
async fn a_one_shot_call_is_admitted_then_recorded_once_with_its_tokens() {
    let gate = Arc::new(FakeGate::default());
    let answer = gated(vec![text("ok"), done()], &gate)
        .complete_one_shot(&one_shot())
        .await
        .unwrap();
    assert_eq!(answer.text, "ok");
    assert_eq!(gate.asked(), admitted_then_recorded());
}

#[tokio::test]
async fn a_plain_completion_passes_the_gate() {
    let gate = Arc::new(FakeGate::default());
    gated(vec![text("ok"), done()], &gate)
        .complete_with_usage("s", "u")
        .await
        .unwrap();
    assert_eq!(gate.asked(), admitted_then_recorded());
}

#[tokio::test]
async fn a_completion_with_images_passes_the_gate() {
    let gate = Arc::new(FakeGate::default());
    let request = ImageRequest {
        system: "s",
        text: "u",
        images: &[],
        max_tokens: None,
        private: true,
    };
    gated(vec![text("ok"), done()], &gate)
        .complete_with_images(&request)
        .await
        .unwrap();
    assert_eq!(gate.asked(), admitted_then_recorded());
}

#[tokio::test]
async fn a_completion_with_attachments_passes_the_gate() {
    let gate = Arc::new(FakeGate::default());
    let request = crate::one_shot::OneShotAttachmentRequest {
        request: one_shot(),
        attachments: &[],
    };
    gated(vec![text("ok"), done()], &gate)
        .complete_with_attachments(&request)
        .await
        .unwrap();
    assert_eq!(gate.asked(), admitted_then_recorded());
}

#[tokio::test]
async fn a_round_barred_from_tool_calls_passes_the_gate() {
    use tokio_stream::StreamExt as _;
    let gate = Arc::new(FakeGate::default());
    let client = gated(vec![text("ok"), done()], &gate);
    let request = StreamRequest {
        system: "s",
        system_date_suffix: "",
        messages: &[],
        tools: &[],
        thinking: &ThinkingConfig::Disabled,
        max_tokens_override: None,
    };
    let mut stream = client
        .observed_stream_without_tool_calls(&tracing::Span::none(), request)
        .await
        .unwrap();
    while stream.next().await.is_some() {}
    assert_eq!(gate.asked(), admitted_then_recorded());
}

#[tokio::test]
async fn a_single_turn_returns_the_tool_calls_and_passes_the_gate() {
    let gate = Arc::new(FakeGate::default());
    let call = ToolCallChunk {
        id: "t1".into(),
        name: "open_panel".into(),
        input: json!({ "panel": "sales" }),
        provider_data: None,
    };
    let script = vec![text("on it"), Ok(Chunk::ToolCall(call)), done()];
    let messages = [json!({ "role": "user", "content": "show sales" })];
    let answer = gated(script, &gate)
        .single_turn(&TurnRequest {
            system: "s",
            messages: &messages,
            tools: &[],
            max_tokens: Some(64),
        })
        .await
        .unwrap();
    assert_eq!(answer.text, "on it");
    assert_eq!(answer.tool_calls.len(), 1);
    assert_eq!(answer.tool_calls[0].name, "open_panel");
    assert_eq!(answer.usage.unwrap().output_tokens, 7);
    assert_eq!(gate.asked(), admitted_then_recorded());
}

#[tokio::test]
async fn a_single_turn_of_tool_calls_only_is_an_answer() {
    let call = ToolCallChunk {
        id: "t1".into(),
        name: "open_panel".into(),
        input: json!({}),
        provider_data: None,
    };
    let client = LlmClient::with_provider(Scripted::new(vec![Ok(Chunk::ToolCall(call))]));
    let answer = client
        .single_turn(&TurnRequest {
            system: "",
            messages: &[],
            tools: &[],
            max_tokens: None,
        })
        .await
        .unwrap();
    assert!(answer.text.is_empty());
    assert_eq!(answer.tool_calls.len(), 1);
    assert!(answer.usage.is_none(), "the provider reported none");
}

#[tokio::test]
async fn a_refused_call_never_reaches_the_provider_and_records_nothing() {
    let gate = FakeGate::refusing(LlmRefusal::Paused);
    let provider = Scripted::new(vec![text("ok"), done()]);
    let seen = provider.seen.clone();
    let schema = ResponseSchema {
        name: "answer".into(),
        schema: json!({ "type": "object" }),
    };
    let request = OneShotRequest {
        schema: Some(&schema),
        ..one_shot()
    };
    let error = LlmClient::with_provider(provider)
        .with_call_gate(gate.clone(), caller())
        .complete_one_shot(&request)
        .await
        .unwrap_err();
    assert!(
        matches!(error, LlmError::Refused(LlmRefusal::Paused)),
        "{error}"
    );
    assert_eq!(crate::genai::error_type(&error), "refused");
    assert!(
        seen.lock().unwrap().schema.is_none(),
        "the provider was not asked"
    );
    assert_eq!(gate.asked(), vec![Asked::Admit(caller())]);
}

#[tokio::test]
async fn a_gate_that_cannot_answer_refuses_the_call() {
    let gate = FakeGate::refusing(LlmRefusal::Unavailable("db down".into()));
    let error = gated(vec![text("ok"), done()], &gate)
        .complete_one_shot(&one_shot())
        .await
        .unwrap_err();
    assert!(matches!(error, LlmError::Refused(_)), "{error}");
    assert!(gate.recorded().is_empty());
}

#[tokio::test]
async fn a_stream_that_fails_is_recorded_once_as_failed() {
    let gate = Arc::new(FakeGate::default());
    let limited = || LlmError::RateLimit {
        message: "slow down".into(),
        retry_after: None,
    };
    gated(vec![text("par"), Err(limited()), Err(limited())], &gate)
        .complete_one_shot(&one_shot())
        .await
        .unwrap_err();
    assert_eq!(gate.recorded(), vec![LlmCallUsage::failed("fake-model")]);
}

/// A provider whose request never opens.
struct Unreachable;

#[async_trait::async_trait]
impl LlmProvider for Unreachable {
    async fn stream(
        &self,
        _: &str,
        _: &str,
        _: &[serde_json::Value],
        _: &[agentic_core::tools::ToolDef],
        _: &ThinkingConfig,
        _: Option<&ResponseSchema>,
        _: Option<u32>,
    ) -> Result<ChunkStream, LlmError> {
        // bca: suppress(nargs) -- the LlmProvider trait fixes this signature
        Err(LlmError::Transient("connect refused".into()))
    }
    fn assistant_message(&self, _: &[ContentBlock]) -> serde_json::Value {
        unreachable!()
    }
    fn tool_result_messages(&self, _: &[(String, String, bool)]) -> Vec<serde_json::Value> {
        unreachable!()
    }
    fn model_name(&self) -> &str {
        "far-model"
    }
}

#[tokio::test]
async fn a_request_that_never_opens_is_recorded_as_failed() {
    let gate = Arc::new(FakeGate::default());
    LlmClient::with_provider(Unreachable)
        .with_call_gate(gate.clone(), caller())
        .complete_one_shot(&one_shot())
        .await
        .unwrap_err();
    assert_eq!(
        gate.asked(),
        vec![
            Asked::Admit(caller()),
            Asked::Record(caller(), LlmCallUsage::failed("far-model")),
        ]
    );
}

#[tokio::test]
async fn a_stream_with_no_usage_is_a_call_with_no_tokens() {
    let gate = Arc::new(FakeGate::default());
    gated(vec![text("ok")], &gate)
        .complete_one_shot(&one_shot())
        .await
        .unwrap();
    assert_eq!(
        gate.recorded(),
        vec![LlmCallUsage::answered("fake-model", &Usage::default())]
    );
}

#[tokio::test]
async fn a_record_that_is_not_written_does_not_fail_the_call() {
    let gate = Arc::new(FakeGate {
        record_fails: true,
        ..FakeGate::default()
    });
    let answer = gated(vec![text("ok"), done()], &gate)
        .complete_one_shot(&one_shot())
        .await
        .unwrap();
    assert_eq!(answer.text, "ok");
}

#[tokio::test]
async fn a_client_with_no_gate_sends_its_request() {
    let answer = LlmClient::with_provider(Scripted::new(vec![text("ok"), done()]))
        .complete_one_shot(&one_shot())
        .await
        .unwrap();
    assert_eq!(answer.text, "ok");
}
