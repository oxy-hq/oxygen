//! A one-shot completion with a JSON schema and its usage:
//! [`OneShotCompleter::complete_request`], beside
//! [`OneShotCompleter::complete`].
//!
//! One message, no tools, no history, no thinking. What it returns is the
//! model's text and the [`Usage`] the provider reported, stop reason
//! included, so a caller that bills or limits can tell a finished answer
//! from one cut at `max_tokens`. A request marked `private` records no
//! prompt, no answer and no provider message on the inference span.

use agentic_core::llm::{ResponseSchema, Usage};

use super::OneShotCompleter;
use crate::documents::{Attachment, AttachmentError, AttachmentKind};

/// One completion to run.
pub struct OneShotRequest<'a> {
    pub system: &'a str,
    pub user: &'a str,
    /// The answer must be JSON matching this. Providers adapt it to their strict form.
    pub schema: Option<&'a ResponseSchema>,
    pub max_tokens: Option<u32>,
    /// Record no prompt and no answer on the inference span.
    pub private: bool,
}

/// One completion to run whose user message carries attachments (pictures and
/// PDFs, in the order given) before `request.user`. Beside [`OneShotRequest`]
/// so the requests that exist are not touched.
pub struct OneShotAttachmentRequest<'a> {
    pub request: OneShotRequest<'a>,
    pub attachments: &'a [Attachment],
}

/// What the model said and what it cost.
#[derive(Debug)]
pub struct OneShotAnswer {
    pub text: String,
    pub usage: Usage,
}

/// Why [`OneShotCompleter::complete_request`] did not answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OneShotError {
    /// The low-cardinality class the inference span records (`auth`,
    /// `rate_limit`, `transient`, `http`, `parse`, ...).
    pub class: &'static str,
    /// The provider's own words, which a caller that stores or shows what
    /// it gets keeps out of what it stores or shows.
    pub message: String,
}

impl std::fmt::Display for OneShotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the model call failed ({}): {}",
            self.class, self.message
        )
    }
}

impl std::error::Error for OneShotError {}

impl OneShotCompleter {
    /// Run one completion of `request`. With a schema the answer is JSON
    /// shaped by it (a schema the provider would refuse is not sent: class
    /// `schema_refused`); it may still fail to parse when the model stopped at
    /// `max_tokens`, which `usage.stop_reason` says.
    pub async fn complete_request(
        &self,
        request: &OneShotRequest<'_>,
    ) -> Result<OneShotAnswer, OneShotError> {
        if let Some(message) = self.client.response_schema_refusal(request.schema) {
            return Err(OneShotError {
                class: "schema_refused",
                message,
            });
        }
        self.client
            .complete_one_shot(request)
            .await
            .map_err(|e| OneShotError {
                class: crate::genai::error_type(&e),
                message: e.to_string(),
            })
    }
}

/// Why [`OneShotCompleter::complete_with_attachments`] did not answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OneShotAttachmentError {
    /// The provider, or its model, takes no attachments of this kind. The
    /// same request without them may still be answered.
    NotSupported(AttachmentKind),
    /// The request is past a bound the provider documents; it was not sent.
    LimitExceeded(String),
    /// The response schema is one the provider's API would refuse; it was not
    /// sent. The text names the schema's own properties.
    SchemaRefused(String),
    /// The call failed otherwise.
    Failed(OneShotError),
}

impl std::fmt::Display for OneShotAttachmentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotSupported(kind) => write!(f, "{} not supported", kind.plural()),
            Self::LimitExceeded(why) => write!(f, "attachment limit exceeded: {why}"),
            Self::SchemaRefused(why) => f.write_str(why),
            Self::Failed(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for OneShotAttachmentError {}

impl OneShotCompleter {
    /// Run one completion of `request`, whose user message carries its
    /// attachments first. Everything [`Self::complete_request`] promises
    /// holds; a provider that takes no such attachment answers
    /// [`OneShotAttachmentError::NotSupported`] and nothing is sent.
    pub async fn complete_with_attachments(
        &self,
        request: &OneShotAttachmentRequest<'_>,
    ) -> Result<OneShotAnswer, OneShotAttachmentError> {
        self.client
            .complete_with_attachments(request)
            .await
            .map_err(|e| match e {
                AttachmentError::NotSupported(kind) => OneShotAttachmentError::NotSupported(kind),
                AttachmentError::LimitExceeded(why) => OneShotAttachmentError::LimitExceeded(why),
                AttachmentError::SchemaRefused(why) => OneShotAttachmentError::SchemaRefused(why),
                AttachmentError::Llm(e) => OneShotAttachmentError::Failed(OneShotError {
                    class: crate::genai::error_type(&e),
                    message: e.to_string(),
                }),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::one_shot::fakes::Scripted;
    use crate::{LlmClient, LlmError};

    #[tokio::test]
    async fn a_schema_a_strict_provider_would_refuse_is_not_sent() {
        let provider = Scripted::new(vec![]).strict();
        let seen = provider.seen.clone();
        let completer = OneShotCompleter {
            client: LlmClient::with_provider(provider),
            model: "fake-model".into(),
        };
        let schema = ResponseSchema {
            name: "answer".into(),
            schema: serde_json::json!({
                "type": "object",
                "additionalProperties": false,
                "properties": { "note": { "type": ["string", "null"] } }
            }),
        };
        let request = OneShotRequest {
            system: "s",
            user: "u",
            schema: Some(&schema),
            max_tokens: None,
            private: true,
        };
        let error = completer.complete_request(&request).await.unwrap_err();
        assert_eq!(error.class, "schema_refused");
        assert!(
            error
                .message
                .contains("property 'note' is not in 'required'"),
            "{}",
            error.message
        );
        assert!(seen.lock().unwrap().schema.is_none());
    }

    #[tokio::test]
    async fn provider_error_keeps_its_class() {
        let limited = LlmError::RateLimit {
            message: "slow down".into(),
            retry_after: None,
        };
        let completer = OneShotCompleter {
            client: LlmClient::with_provider(Scripted::new(vec![Err(limited)])),
            model: "fake-model".into(),
        };
        let request = OneShotRequest {
            system: "s",
            user: "u",
            schema: None,
            max_tokens: None,
            private: true,
        };
        let error = match completer.complete_request(&request).await {
            Err(e) => e,
            Ok(_) => panic!("answered"),
        };
        assert_eq!(error.class, "rate_limit");
        assert!(error.message.contains("slow down"), "{}", error.message);
    }
}
