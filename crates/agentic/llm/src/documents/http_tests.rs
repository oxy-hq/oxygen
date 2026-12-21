//! The providers against a fake on a loopback port: the request each one
//! really sends for a PDF and a picture beside text and a response schema, a
//! text-only request unchanged, a request past a bound never sent, a refusal
//! told from a failure, and what the span is given.

use serde_json::{Value, json};
use tracing_subscriber::Registry;
use tracing_subscriber::layer::SubscriberExt;
use wiremock::MockServer;

use super::tests::pdf;
use super::*;
use crate::images::http_tests::{
    ANTHROPIC_SSE, CHAT_SSE, Capture, RESPONSES_SSE, fake, header, sent, streaming,
};
use crate::images::tests::png;
use crate::one_shot::{OneShotAttachmentRequest, OneShotRequest};
use crate::{
    AnthropicProvider, LlmClient, OpenAiCompatProvider, OpenAiProvider, ResponseSchema, StopReason,
};

fn schema() -> ResponseSchema {
    ResponseSchema {
        name: "answer".to_string(),
        schema: json!({ "type": "object", "properties": { "total": { "type": "number" } },
            "required": ["total"], "additionalProperties": false }),
    }
}

fn base<'a>(schema: Option<&'a ResponseSchema>) -> OneShotRequest<'a> {
    OneShotRequest {
        system: "Read the invoice.",
        user: "What is the total?",
        schema,
        max_tokens: Some(700),
        private: true,
    }
}

fn attachments() -> Vec<Attachment> {
    vec![
        Attachment::Pdf(pdf(64).titled("invoice")),
        Attachment::Image(ImageInput::png(png(100, 100, 48))),
    ]
}

fn anthropic(server: &MockServer) -> LlmClient {
    let base = format!("{}/v1", server.uri());
    LlmClient::with_provider(AnthropicProvider::with_base_url(
        "sk-fake",
        "claude-sonnet-5",
        base,
    ))
}

fn openai(server: &MockServer) -> LlmClient {
    let base = format!("{}/v1", server.uri());
    LlmClient::with_provider(OpenAiProvider::with_base_url("sk-fake", "gpt-5.5", base))
}

fn compat(server: &MockServer) -> LlmClient {
    let base = format!("{}/v1", server.uri());
    LlmClient::with_provider(OpenAiCompatProvider::new("sk-fake", "qwen3", base))
}

#[tokio::test]
async fn anthropic_is_sent_a_document_block_a_picture_text_and_the_schema() {
    let server = streaming("/v1/messages", ANTHROPIC_SSE).await;
    let (schema, attached) = (schema(), attachments());
    let answer = anthropic(&server)
        .complete_with_attachments(&OneShotAttachmentRequest {
            request: base(Some(&schema)),
            attachments: &attached,
        })
        .await
        .unwrap();
    assert_eq!(answer.text, "the header moved");
    assert_eq!(answer.usage.input_tokens, 900);
    assert_eq!(answer.usage.stop_reason, StopReason::EndTurn);

    let (request, body) = sent(&server).await;
    assert_eq!(header(&request, "x-api-key"), "sk-fake");
    let (Attachment::Pdf(doc), Attachment::Image(pic)) = (&attached[0], &attached[1]) else {
        unreachable!()
    };
    assert_eq!(
        body["messages"],
        json!([{ "role": "user", "content": [
            { "type": "document", "title": "invoice",
              "source": { "type": "base64", "media_type": "application/pdf", "data": doc.base64() } },
            { "type": "image", "source": { "type": "base64", "media_type": "image/png",
                "data": pic.base64() } },
            { "type": "text", "text": "What is the total?" },
        ] }])
    );
    assert!(
        body["output_config"].to_string().contains("total"),
        "the schema is sent: {body}"
    );
    assert_eq!(body["max_tokens"], 700);
}

#[tokio::test]
async fn openai_is_sent_an_input_file_and_an_input_image() {
    let server = streaming("/v1/responses", RESPONSES_SSE).await;
    let (schema, attached) = (schema(), attachments());
    openai(&server)
        .complete_with_attachments(&OneShotAttachmentRequest {
            request: base(Some(&schema)),
            attachments: &attached,
        })
        .await
        .unwrap();
    let (_, body) = sent(&server).await;
    let (Attachment::Pdf(doc), Attachment::Image(pic)) = (&attached[0], &attached[1]) else {
        unreachable!()
    };
    assert_eq!(
        body["input"],
        json!([{ "type": "message", "role": "user", "content": [
            { "type": "input_file", "filename": "invoice.pdf", "file_data": doc.data_url() },
            { "type": "input_image", "image_url": pic.data_url() },
            { "type": "input_text", "text": "What is the total?" },
        ] }])
    );
    assert!(body["text"].to_string().contains("total"), "{body}");
}

#[tokio::test]
async fn a_chat_completions_backend_takes_pictures_but_is_told_no_to_a_pdf() {
    let server = streaming("/v1/chat/completions", CHAT_SSE).await;
    let client = compat(&server);
    let pdf_only = [Attachment::Pdf(pdf(64))];
    let refused = client
        .complete_with_attachments(&OneShotAttachmentRequest {
            request: base(None),
            attachments: &pdf_only,
        })
        .await;
    assert!(
        matches!(
            refused,
            Err(AttachmentError::NotSupported(AttachmentKind::Pdf))
        ),
        "{refused:?}"
    );
    assert!(server.received_requests().await.unwrap().is_empty());

    let picture = [Attachment::Image(ImageInput::png(png(100, 100, 48)))];
    let answer = client
        .complete_with_attachments(&OneShotAttachmentRequest {
            request: base(None),
            attachments: &picture,
        })
        .await
        .unwrap();
    assert_eq!(answer.text, "the header moved");
    let (_, body) = sent(&server).await;
    assert_eq!(body["messages"][1]["content"][0]["type"], "image_url");
}

/// With no attachments the request is the one `complete_one_shot` sends,
/// byte for byte, on every provider.
#[tokio::test]
async fn without_attachments_the_request_is_the_one_shot_request_unchanged() {
    for (route, sse, make) in [
        (
            "/v1/messages",
            ANTHROPIC_SSE,
            anthropic as fn(&MockServer) -> LlmClient,
        ),
        ("/v1/responses", RESPONSES_SSE, openai),
        ("/v1/chat/completions", CHAT_SSE, compat),
    ] {
        let schema = schema();
        let one_shot = streaming(route, sse).await;
        make(&one_shot)
            .complete_one_shot(&base(Some(&schema)))
            .await
            .unwrap();
        let attached = streaming(route, sse).await;
        make(&attached)
            .complete_with_attachments(&OneShotAttachmentRequest {
                request: base(Some(&schema)),
                attachments: &[],
            })
            .await
            .unwrap();
        let (_, want) = sent(&one_shot).await;
        let (_, got) = sent(&attached).await;
        assert_eq!(got, want, "{route}");
    }
}

#[tokio::test]
async fn a_request_past_a_documented_bound_is_not_sent() {
    // The fake is not api.anthropic.com, so Anthropic's 20 MB request bound
    // holds: 16 MB is 21.4 MB as base64.
    let server = streaming("/v1/messages", ANTHROPIC_SSE).await;
    let big = [Attachment::Pdf(pdf(16_000_000))];
    let refused = anthropic(&server)
        .complete_with_attachments(&OneShotAttachmentRequest {
            request: base(None),
            attachments: &big,
        })
        .await;
    assert!(
        matches!(&refused, Err(AttachmentError::LimitExceeded(why))
            if why.contains("past the 20000000 one request may be")),
        "{refused:?}"
    );
    // OpenAI: one PDF is 50 MB at most.
    let responses = streaming("/v1/responses", RESPONSES_SSE).await;
    let huge = [Attachment::Pdf(pdf(50_000_001))];
    let refused = openai(&responses)
        .complete_with_attachments(&OneShotAttachmentRequest {
            request: base(None),
            attachments: &huge,
        })
        .await;
    assert!(
        matches!(&refused, Err(AttachmentError::LimitExceeded(why))
            if why.contains("one PDF may be")),
        "{refused:?}"
    );
    assert!(server.received_requests().await.unwrap().is_empty());
    assert!(responses.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_refusal_of_the_pdf_and_a_failed_call_are_told_apart() {
    let pdfs = [Attachment::Pdf(pdf(64))];
    let ask = |client: LlmClient| {
        let pdfs = pdfs.clone();
        async move {
            client
                .complete_with_attachments(&OneShotAttachmentRequest {
                    request: base(None),
                    attachments: &pdfs,
                })
                .await
        }
    };
    let no_pdf = json!({ "error": { "message": "this model does not support PDF input" } });
    let server = fake(
        "/v1/responses",
        400,
        &no_pdf.to_string(),
        "application/json",
    )
    .await;
    let refused = ask(openai(&server)).await;
    assert!(
        matches!(
            refused,
            Err(AttachmentError::NotSupported(AttachmentKind::Pdf))
        ),
        "{refused:?}"
    );
    let too_long = json!({ "error": { "message": "prompt is too long" } });
    let server = fake(
        "/v1/responses",
        400,
        &too_long.to_string(),
        "application/json",
    )
    .await;
    let failed = ask(openai(&server)).await;
    assert!(matches!(failed, Err(AttachmentError::Llm(_))), "{failed:?}");
}

/// The span fields of one answered call that carried [`attachments`].
async fn recorded(private: bool) -> std::collections::HashMap<String, String> {
    let server = streaming("/v1/messages", ANTHROPIC_SSE).await;
    let client = anthropic(&server);
    let attached = attachments();
    let asked = OneShotAttachmentRequest {
        request: OneShotRequest {
            private,
            ..base(None)
        },
        attachments: &attached,
    };
    let capture = Capture::default();
    let answer = {
        let _guard = tracing::subscriber::set_default(Registry::default().with(capture.clone()));
        client.complete_with_attachments(&asked).await
    };
    assert!(answer.is_ok(), "{answer:?}");
    let fields = capture.0.lock().unwrap().clone();
    fields
}

#[tokio::test]
async fn the_span_names_each_attachment_and_never_holds_its_bytes() {
    let fields = recorded(false).await;
    let input: Value = serde_json::from_str(&fields["gen_ai.input.messages"]).unwrap();
    assert_eq!(
        input[0]["content"][0],
        json!({ "type": "document", "media_type": "application/pdf", "bytes": 64,
            "title": "invoice" })
    );
    assert_eq!(input[0]["content"][1]["bytes"], 48);
    let all = format!("{fields:?}");
    assert!(!all.contains("JVBERi"), "{all}");
    assert!(!all.contains("iVBORw0KGgo"), "{all}");
}

#[tokio::test]
async fn a_private_request_records_no_prompt_and_no_answer() {
    let fields = recorded(true).await;
    assert_eq!(fields["gen_ai.input.messages"], "[]");
    let all = format!("{fields:?}");
    for kept_out in [
        "What is the total",
        "Read the invoice",
        "the header moved",
        "invoice\"",
        "JVBERi",
    ] {
        assert!(!all.contains(kept_out), "{kept_out}: {all}");
    }
}
