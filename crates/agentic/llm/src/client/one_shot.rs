//! [`LlmClient::complete_one_shot`]: one user message, no tools, answered
//! with its text and usage, optionally shaped by a JSON schema. See
//! [`crate::one_shot`] for what a host gets from it.

use std::sync::{Arc, Mutex};

use serde_json::json;
use tracing::Instrument as _;

use super::LlmClient;
use super::images::{Aside, text_aside};
use crate::genai::{self, ChunkStream, InferenceRequest};
use crate::one_shot::{OneShotAnswer, OneShotRequest};
use crate::{Chunk, LlmError, ResponseSchema, StopReason, Usage};

/// The first error of a stream, kept aside as it passes.
type ErrorAside = Arc<Mutex<Option<LlmError>>>;

/// `error` without the provider's words. A provider's refusal often quotes
/// the request, so a private call shows its span only this.
fn scrubbed(error: &LlmError) -> LlmError {
    match error {
        LlmError::Http(_) => LlmError::Http(String::new()),
        LlmError::Transient(_) => LlmError::Transient(String::new()),
        LlmError::Auth(_) => LlmError::Auth(String::new()),
        LlmError::Parse(_) => LlmError::Parse(String::new()),
        LlmError::RateLimit { retry_after, .. } => LlmError::RateLimit {
            message: String::new(),
            retry_after: *retry_after,
        },
        LlmError::EmptyResponse { .. } => LlmError::EmptyResponse {
            reason: String::new(),
        },
        // The rest carry history or partial text, none of which a one-shot
        // call can produce; their display is a fixed sentence.
        other => LlmError::Parse(crate::genai::error_type(other).to_string()),
    }
}

/// `inner` with each error replaced by its [`scrubbed`] form, and the first
/// real one kept in `kept` for the caller.
fn error_aside(inner: ChunkStream, kept: ErrorAside) -> ChunkStream {
    Box::pin(async_stream::stream! {
        use tokio_stream::StreamExt as _;
        let mut inner = inner;
        while let Some(item) = inner.next().await {
            match item {
                Err(error) => {
                    let shown = scrubbed(&error);
                    kept.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(error);
                    yield Err(shown);
                }
                other => yield other,
            }
        }
    })
}

/// Every text chunk of `stream`, joined, and the usage its `Done` carried.
async fn text_and_usage(stream: ChunkStream) -> Result<(String, Usage), LlmError> {
    use tokio_stream::StreamExt as _;
    let mut text = String::new();
    let mut usage = Usage::default();
    let mut stream = std::pin::pin!(stream);
    while let Some(chunk) = stream.next().await {
        match chunk? {
            Chunk::Text(t) => text.push_str(&t),
            Chunk::Done(u) => usage = u,
            _ => {}
        }
    }
    Ok((text, usage))
}

/// How many violations a refusal lists before it counts the rest.
const REFUSAL_LISTED: usize = 5;

impl LlmClient {
    /// Why `schema` must not be sent to this client's provider, in the
    /// platform's own words; `None` when it may be. A provider that sends a
    /// schema in OpenAI strict mode refuses one that is not closed and whole,
    /// and says only "http" of it, so the call is not made. The words are the
    /// author's own property paths: never the prompt, never the provider's.
    pub fn response_schema_refusal(&self, schema: Option<&ResponseSchema>) -> Option<String> {
        let schema = schema?;
        // The author never sees the platform's name for the schema.
        let found = self
            .provider
            .response_schema_refusals(&schema.schema, "schema");
        let (first, rest) = found.split_at(found.len().min(REFUSAL_LISTED));
        if first.is_empty() {
            return None;
        }
        let more = match rest.len() {
            0 => String::new(),
            n => format!("; and {n} more"),
        };
        Some(format!(
            "the response schema is not accepted by this workspace's model (OpenAI strict mode): {}{more}",
            first.join("; ")
        ))
    }

    /// Send one user message and return the assistant's text and the usage
    /// the provider reported. No tools, no history, no thinking.
    ///
    /// `request.schema` goes to the provider as its response schema. A
    /// private request leaves the prompt, the answer and the provider's
    /// words out of the inference span; the returned error keeps them.
    pub async fn complete_one_shot(
        &self,
        request: &OneShotRequest<'_>,
    ) -> Result<OneShotAnswer, LlmError> {
        let message = json!({ "role": "user", "content": request.user });
        self.run_one_shot(request, &message, std::slice::from_ref(&message))
            .await
    }

    /// Send `message`, which `request` describes, and read its answer. What
    /// the span records of it is `recorded`, which is `message` itself unless
    /// the caller must keep something out of the span (attachments' bytes).
    pub(super) async fn run_one_shot(
        &self,
        request: &OneShotRequest<'_>,
        message: &serde_json::Value,
        recorded: &[serde_json::Value],
    ) -> Result<OneShotAnswer, LlmError> {
        let span = self.one_shot_span(request, recorded);
        let failure: ErrorAside = ErrorAside::default();
        let answered = async {
            let started = std::time::Instant::now();
            // One shot: nothing re-sends the message, so it is not cached.
            let opened = self
                .gated(self.provider.stream_one_shot(
                    request.system,
                    message,
                    request.schema,
                    request.max_tokens,
                ))
                .await;
            let stream = opened.map_err(|e| {
                let hidden;
                let seen = if request.private {
                    hidden = scrubbed(&e);
                    &hidden
                } else {
                    &e
                };
                genai::record_error(&span, seen);
                e
            })?;
            let (stream, text_kept) = if request.private {
                let (stream, text) = text_aside(stream);
                (error_aside(stream, failure.clone()), text)
            } else {
                (stream, Aside::default())
            };
            let observed = genai::observe(span.clone(), started, stream, self.genai.redact.clone());
            let (shown, usage) = text_and_usage(observed).await.map_err(|e| {
                failure
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .take()
                    .unwrap_or(e)
            })?;
            let kept = std::mem::take(&mut *text_kept.lock().unwrap_or_else(|e| e.into_inner()));
            Ok::<_, LlmError>((shown + &kept, usage))
        };
        let (text, usage) = answered.instrument(span.clone()).await?;
        if text.is_empty() {
            // Cut at `max_tokens` with no text: the budget went on thinking.
            // Its own class, so a caller can say "raise the budget" rather
            // than "could not parse".
            let err = if usage.stop_reason == StopReason::MaxTokens {
                LlmError::EmptyResponse {
                    reason: "max_tokens was reached before any text was written".into(),
                }
            } else {
                LlmError::Parse("no text content in response".into())
            };
            genai::record_error(&span, &err);
            return Err(err);
        }
        Ok(OneShotAnswer { text, usage })
    }

    /// [`Self::observed_stream`] for a request that is one user `message`
    /// and nothing else: opened with
    /// [`LlmProvider::stream_one_shot`](crate::LlmProvider::stream_one_shot),
    /// so no cache entry is written for a message no later request repeats.
    pub(crate) async fn observed_stream_one_shot(
        &self,
        span: &tracing::Span,
        system: &str,
        message: &serde_json::Value,
        max_tokens: Option<u32>,
    ) -> Result<ChunkStream, LlmError> {
        let started = std::time::Instant::now();
        let opened = self
            .provider
            .stream_one_shot(system, message, None, max_tokens);
        let stream = (self.gated(opened).await).inspect_err(|e| genai::record_error(span, e))?;
        let redact = self.genai.redact.clone();
        Ok(genai::observe(span.clone(), started, stream, redact))
    }

    /// The inference span of `request`; nothing of the prompt when it is
    /// private.
    fn one_shot_span(
        &self,
        request: &OneShotRequest<'_>,
        messages: &[serde_json::Value],
    ) -> tracing::Span {
        let (system, recorded) = if request.private {
            ("", &[][..])
        } else {
            (request.system, messages)
        };
        genai::inference_span(
            &*self.provider,
            &self.genai,
            &InferenceRequest {
                system,
                messages: recorded,
                max_tokens: request.max_tokens,
                tool_count: 0,
                structured_output: request.schema.is_some(),
                state: None,
                round: None,
            },
        )
    }
}

/// A scripted provider for this call's tests, here and in
/// `crate::one_shot`'s.
#[cfg(test)]
pub(crate) mod fakes {
    use std::sync::{Arc, Mutex};

    use crate::genai::ChunkStream;
    use crate::{Chunk, LlmError, LlmProvider, ResponseSchema, ThinkingConfig};

    /// What the provider was asked: the system prompt, the response schema
    /// (name and body), the token cap, and whether it came in as a one-shot
    /// call ([`LlmProvider::stream_one_shot`]) rather than a bare `stream`.
    #[derive(Clone, Default, Debug)]
    pub(crate) struct Seen {
        pub system: String,
        pub schema: Option<(String, serde_json::Value)>,
        pub max_tokens: Option<u32>,
        pub one_shot: bool,
    }

    /// Answers `stream` with `script`, once, and writes down the request.
    pub(crate) struct Scripted {
        script: Mutex<Option<Vec<Result<Chunk, LlmError>>>>,
        /// Sends response schemas in OpenAI strict mode, as the OpenAI
        /// providers do (they close objects themselves).
        strict: bool,
        pub seen: Arc<Mutex<Seen>>,
    }

    impl Scripted {
        pub(crate) fn new(script: Vec<Result<Chunk, LlmError>>) -> Self {
            Self {
                script: Mutex::new(Some(script)),
                strict: false,
                seen: Arc::default(),
            }
        }

        /// This provider sends response schemas in OpenAI strict mode.
        pub(crate) fn strict(mut self) -> Self {
            self.strict = true;
            self
        }
    }

    #[async_trait::async_trait]
    impl LlmProvider for Scripted {
        async fn stream(
            &self,
            system: &str,
            _: &str,
            _: &[serde_json::Value],
            _: &[agentic_core::tools::ToolDef],
            _: &ThinkingConfig,
            response_schema: Option<&ResponseSchema>,
            max_tokens: Option<u32>,
        ) -> Result<ChunkStream, LlmError> {
            // bca: suppress(nargs) -- the LlmProvider trait fixes this signature
            *self.seen.lock().unwrap() = Seen {
                system: system.to_string(),
                schema: response_schema.map(|s| (s.name.clone(), s.schema.clone())),
                max_tokens,
                one_shot: false,
            };
            let script = self.script.lock().unwrap().take().expect("one call");
            Ok(Box::pin(tokio_stream::iter(script)))
        }
        async fn stream_one_shot(
            &self,
            system: &str,
            message: &serde_json::Value,
            response_schema: Option<&ResponseSchema>,
            max_tokens: Option<u32>,
        ) -> Result<ChunkStream, LlmError> {
            let messages = std::slice::from_ref(message);
            let off = ThinkingConfig::Off;
            let opened = self.stream(system, "", messages, &[], &off, response_schema, max_tokens);
            let stream = opened.await?;
            self.seen.lock().unwrap().one_shot = true;
            Ok(stream)
        }
        fn assistant_message(&self, _: &[crate::ContentBlock]) -> serde_json::Value {
            unreachable!()
        }
        fn tool_result_messages(&self, _: &[(String, String, bool)]) -> Vec<serde_json::Value> {
            unreachable!()
        }
        fn response_schema_refusals(&self, schema: &serde_json::Value, path: &str) -> Vec<String> {
            match self.strict {
                true => crate::openai::strict_schema_refusals(schema, path),
                false => Vec::new(),
            }
        }
        fn model_name(&self) -> &str {
            "fake-model"
        }
        fn provider_name(&self) -> &str {
            "fake"
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use serde_json::json;
    use tracing::field::{Field, Visit};
    use tracing_subscriber::layer::{Context, SubscriberExt};
    use tracing_subscriber::{Layer, Registry};

    use super::fakes::{Scripted, Seen};
    use super::*;
    use crate::StopReason;
    use crate::documents::AttachmentError;
    use crate::one_shot::OneShotAttachmentRequest;

    fn request<'a>(schema: Option<&'a ResponseSchema>, private: bool) -> OneShotRequest<'a> {
        OneShotRequest {
            system: "SYSTEM-SECRET",
            user: "USER-SECRET",
            schema,
            max_tokens: Some(321),
            private,
        }
    }

    fn done(usage: Usage) -> Result<Chunk, LlmError> {
        Ok(Chunk::Done(usage))
    }

    fn text(t: &str) -> Result<Chunk, LlmError> {
        Ok(Chunk::Text(t.to_string()))
    }

    #[tokio::test]
    async fn schema_reaches_the_provider() {
        let provider = Scripted::new(vec![text("{}"), done(Usage::default())]);
        let seen = provider.seen.clone();
        let schema = ResponseSchema {
            name: "answer".into(),
            schema: json!({ "type": "object", "properties": { "total": { "type": "number" } } }),
        };
        LlmClient::with_provider(provider)
            .complete_one_shot(&request(Some(&schema), false))
            .await
            .unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen.schema, Some(("answer".to_string(), schema.schema)));
        assert_eq!(seen.max_tokens, Some(321));
        assert_eq!(seen.system, "SYSTEM-SECRET");
    }

    /// The schema an app author wrote: the inner object leaves a nullable
    /// property out of `required`.
    fn author_schema(required: &[&str]) -> ResponseSchema {
        ResponseSchema {
            name: "answer".into(),
            schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["rows"],
                "properties": { "rows": { "type": "array", "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": required,
                    "properties": {
                        "id": { "type": "string" },
                        "packNote": { "type": ["string", "null"] }
                    }
                } } }
            }),
        }
    }

    #[tokio::test]
    async fn a_strict_provider_refuses_a_schema_it_would_reject_and_sends_nothing() {
        let provider = Scripted::new(vec![text("{}"), done(Usage::default())]).strict();
        let seen = provider.seen.clone();
        let client = LlmClient::with_provider(provider);
        let schema = author_schema(&["id"]);
        let why = client.response_schema_refusal(Some(&schema)).unwrap();
        assert!(why.starts_with("the response schema is not accepted by this workspace's model (OpenAI strict mode): "), "{why}");
        assert!(
            why.contains("'schema.rows[items]': property 'packNote' is not in 'required'"),
            "{why}"
        );
        assert!(
            !why.contains("USER-SECRET") && !why.contains("SYSTEM-SECRET"),
            "{why}"
        );

        let asked = OneShotAttachmentRequest {
            request: request(Some(&schema), true),
            attachments: &[],
        };
        let error = client.complete_with_attachments(&asked).await.unwrap_err();
        assert!(
            matches!(&error, AttachmentError::SchemaRefused(w) if *w == why),
            "{error}"
        );
        // Nothing was sent: the provider's script is untouched and it saw no request.
        assert!(seen.lock().unwrap().schema.is_none());
        assert!(!seen.lock().unwrap().one_shot);
    }

    #[tokio::test]
    async fn a_refusal_lists_five_violations_and_counts_the_rest() {
        let props: serde_json::Map<String, serde_json::Value> = (0..8)
            .map(|i| (format!("p{i}"), json!({ "type": "string" })))
            .collect();
        let schema = ResponseSchema {
            name: "answer".into(),
            schema: json!({ "type": "object", "additionalProperties": false, "properties": props }),
        };
        let client = LlmClient::with_provider(Scripted::new(vec![]).strict());
        let why = client.response_schema_refusal(Some(&schema)).unwrap();
        assert_eq!(why.matches("is not in 'required'").count(), 5, "{why}");
        assert!(why.ends_with("; and 3 more"), "{why}");
    }

    #[tokio::test]
    async fn a_provider_that_is_not_strict_is_sent_the_same_schema() {
        let provider = Scripted::new(vec![text("{}"), done(Usage::default())]);
        let seen = provider.seen.clone();
        let schema = author_schema(&["id"]);
        let asked = OneShotAttachmentRequest {
            request: request(Some(&schema), true),
            attachments: &[],
        };
        LlmClient::with_provider(provider)
            .complete_with_attachments(&asked)
            .await
            .unwrap();
        let sent = seen.lock().unwrap().schema.clone();
        assert_eq!(sent, Some(("answer".to_string(), schema.schema)));
    }

    #[tokio::test]
    async fn a_compliant_schema_on_a_strict_provider_is_sent_unchanged() {
        let provider = Scripted::new(vec![text("{}"), done(Usage::default())]).strict();
        let seen = provider.seen.clone();
        let schema = author_schema(&["id", "packNote"]);
        let asked = OneShotAttachmentRequest {
            request: request(Some(&schema), true),
            attachments: &[],
        };
        let client = LlmClient::with_provider(provider);
        assert_eq!(client.response_schema_refusal(Some(&schema)), None);
        client.complete_with_attachments(&asked).await.unwrap();
        let sent = seen.lock().unwrap().schema.clone();
        assert_eq!(sent, Some(("answer".to_string(), schema.schema)));
    }

    /// The one-shot call reaches the provider as one, so Anthropic
    /// leaves the message out of the prompt cache (`one_shot_body`).
    #[tokio::test]
    async fn one_shot_goes_to_the_provider_as_one() {
        let provider = Scripted::new(vec![text("ok"), done(Usage::default())]);
        let seen = provider.seen.clone();
        LlmClient::with_provider(provider)
            .complete_one_shot(&request(None, false))
            .await
            .unwrap();
        assert!(seen.lock().unwrap().one_shot);
    }

    /// A client over a provider that answers "ok" once, and what it saw.
    fn answering_ok() -> (LlmClient, Arc<Mutex<Seen>>) {
        let provider = Scripted::new(vec![text("ok"), done(Usage::default())]);
        let seen = provider.seen.clone();
        (LlmClient::with_provider(provider), seen)
    }

    /// The other single-message helpers are one-shot calls too: each
    /// reaches the provider through `stream_one_shot`, with its system
    /// prompt and cap.
    #[tokio::test]
    async fn the_single_message_helpers_go_to_the_provider_as_one_shots() {
        let (client, seen) = answering_ok();
        assert_eq!(client.complete("S", "U").await.unwrap(), "ok");
        let seen = seen.lock().unwrap().clone();
        assert!(seen.one_shot && seen.system == "S" && seen.max_tokens.is_none());

        let (client, seen) = answering_ok();
        client.complete_with_max_tokens("S", "U", 7).await.unwrap();
        let seen = seen.lock().unwrap().clone();
        assert!(seen.one_shot && seen.system == "S" && seen.max_tokens == Some(7));

        let (client, seen) = answering_ok();
        let request = crate::ImageRequest {
            system: "S",
            text: "U",
            images: &[],
            max_tokens: Some(9),
            private: false,
        };
        assert_eq!(client.complete_with_images(&request).await.unwrap(), "ok");
        let seen = seen.lock().unwrap().clone();
        assert!(seen.one_shot && seen.system == "S" && seen.max_tokens == Some(9));
    }

    #[tokio::test]
    async fn usage_and_stop_reason_come_back() {
        let usage = Usage {
            input_tokens: 7,
            output_tokens: 3,
            cache_read_input_tokens: 2,
            cache_creation_input_tokens: 1,
            stop_reason: StopReason::MaxTokens,
            ..Default::default()
        };
        let provider = Scripted::new(vec![text("{\"to"), text("tal\":"), done(usage)]);
        let answer = LlmClient::with_provider(provider)
            .complete_one_shot(&request(None, false))
            .await
            .unwrap();
        assert_eq!(answer.text, "{\"total\":");
        assert_eq!(answer.usage.input_tokens, 7);
        assert_eq!(answer.usage.output_tokens, 3);
        assert_eq!(answer.usage.cache_read_input_tokens, 2);
        assert_eq!(answer.usage.cache_creation_input_tokens, 1);
        assert_eq!(answer.usage.stop_reason, StopReason::MaxTokens);
    }

    #[tokio::test]
    async fn empty_answer_is_a_parse_failure() {
        let provider = Scripted::new(vec![done(Usage::default())]);
        let error = LlmClient::with_provider(provider)
            .complete_one_shot(&request(None, false))
            .await
            .unwrap_err();
        assert_eq!(genai::error_type(&error), "parse");
    }

    #[tokio::test]
    async fn empty_answer_cut_at_max_tokens_is_an_empty_response() {
        // Thinking spent the whole budget: no text, stopped at max_tokens.
        let usage = Usage {
            output_tokens: 400,
            stop_reason: StopReason::MaxTokens,
            ..Default::default()
        };
        let provider = Scripted::new(vec![done(usage)]);
        let error = LlmClient::with_provider(provider)
            .complete_one_shot(&request(None, false))
            .await
            .unwrap_err();
        assert_eq!(genai::error_type(&error), "empty_response");
    }

    #[derive(Default, Clone)]
    struct Capture(Arc<Mutex<HashMap<String, String>>>);
    struct Collect<'a>(&'a mut HashMap<String, String>);
    impl Visit for Collect<'_> {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            self.0
                .insert(field.name().to_string(), format!("{value:?}"));
        }
        fn record_str(&mut self, field: &Field, value: &str) {
            self.0.insert(field.name().to_string(), value.to_string());
        }
    }
    impl<S: tracing::Subscriber> Layer<S> for Capture {
        fn on_new_span(
            &self,
            a: &tracing::span::Attributes<'_>,
            _: &tracing::span::Id,
            _: Context<'_, S>,
        ) {
            a.record(&mut Collect(&mut self.0.lock().unwrap()));
        }
        fn on_record(
            &self,
            _: &tracing::span::Id,
            v: &tracing::span::Record<'_>,
            _: Context<'_, S>,
        ) {
            v.record(&mut Collect(&mut self.0.lock().unwrap()));
        }
    }

    /// The span fields of one call that ended with `script`.
    async fn recorded(
        script: Vec<Result<Chunk, LlmError>>,
        private: bool,
    ) -> (HashMap<String, String>, Result<OneShotAnswer, LlmError>) {
        let capture = Capture::default();
        let client = LlmClient::with_provider(Scripted::new(script));
        let answer = {
            let _guard =
                tracing::subscriber::set_default(Registry::default().with(capture.clone()));
            client.complete_one_shot(&request(None, private)).await
        };
        let fields = capture.0.lock().unwrap().clone();
        (fields, answer)
    }

    #[tokio::test]
    async fn private_request_records_no_prompt_and_no_answer() {
        let (fields, answer) =
            recorded(vec![text("ANSWER-SECRET"), done(Usage::default())], true).await;
        assert_eq!(answer.unwrap().text, "ANSWER-SECRET");
        let all = format!("{fields:?}");
        for kept_out in ["SYSTEM-SECRET", "USER-SECRET", "ANSWER-SECRET"] {
            assert!(!all.contains(kept_out), "{kept_out}: {all}");
        }
        assert_eq!(fields["gen_ai.request.max_tokens"], "321");

        // A provider's refusal that quotes the prompt stays off the span and
        // stays in the error the caller gets.
        let quoted = LlmError::Http("rejected USER-SECRET".into());
        let (fields, answer) = recorded(vec![Err(quoted)], true).await;
        let all = format!("{fields:?}");
        assert!(!all.contains("USER-SECRET"), "{all}");
        assert_eq!(fields["error.type"], "http");
        assert!(answer.unwrap_err().to_string().contains("USER-SECRET"));

        // A public one records them, so the checks above can fail.
        let (fields, _) =
            recorded(vec![text("ANSWER-SECRET"), done(Usage::default())], false).await;
        let all = format!("{fields:?}");
        assert!(
            all.contains("USER-SECRET") && all.contains("ANSWER-SECRET"),
            "{all}"
        );
    }
}
