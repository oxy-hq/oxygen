//! [`LlmClient::complete_with_attachments`]: a one-shot completion whose user
//! message carries pictures and PDFs, with a response schema and its usage.
//! See [`crate::documents`] for what it promises.

use serde_json::{Value, json};

use super::LlmClient;
use crate::LlmError;
use crate::documents::{Attachment, AttachmentError, AttachmentKind, DocumentLimits, wire};
use crate::images::refusal;
use crate::one_shot::{OneShotAnswer, OneShotAttachmentRequest};

impl LlmClient {
    /// Send one user message that carries `request.attachments` and then
    /// `request.request.user`, and return the assistant's text and usage. No
    /// tools, no history, no thinking: it is [`Self::complete_one_shot`]
    /// with attachments, so a response schema, `private` and the call gate
    /// work as they do there. With no attachments it sends exactly the
    /// request `complete_one_shot` does.
    ///
    /// A provider with no wire for an attachment, or whose refusal says its
    /// model takes none, answers [`AttachmentError::NotSupported`]; a request
    /// past the provider's documented bounds is not sent
    /// ([`AttachmentError::LimitExceeded`]), as is a response schema the
    /// provider would refuse ([`AttachmentError::SchemaRefused`]).
    pub async fn complete_with_attachments(
        &self,
        request: &OneShotAttachmentRequest<'_>,
    ) -> Result<OneShotAnswer, AttachmentError> {
        if let Some(why) = self.response_schema_refusal(request.request.schema) {
            return Err(AttachmentError::SchemaRefused(why));
        }
        let attachments = request.attachments;
        let message = self.attachment_message(request)?;
        let recorded = if attachments.is_empty() {
            message.clone()
        } else {
            wire::recorded_message(request.request.user, attachments)
        };
        self.run_one_shot(&request.request, &message, &[recorded])
            .await
            .map_err(|e| refused(e, attachments))
    }

    /// The provider-native user message of `request`, or why it cannot be
    /// sent.
    fn attachment_message(
        &self,
        request: &OneShotAttachmentRequest<'_>,
    ) -> Result<Value, AttachmentError> {
        let (text, attachments) = (request.request.user, request.attachments);
        let Some(first) = attachments.first() else {
            return Ok(json!({ "role": "user", "content": text }));
        };
        let Some(image_wire) = self.image_wire else {
            return Err(AttachmentError::NotSupported(first.kind()));
        };
        let other_bytes = request.request.system.len() + text.len();
        DocumentLimits::of(image_wire)
            .check(
                &image_wire.limits(&*self.provider),
                attachments,
                other_bytes,
            )
            .map_err(AttachmentError::LimitExceeded)?;
        wire::message(image_wire, text, attachments)
            .ok_or(AttachmentError::NotSupported(AttachmentKind::Pdf))
    }
}

/// A call's failure as this call reports it. [`LlmError::Http`] is every
/// `4xx` that is not an authentication failure or a rate limit; one whose
/// words say the model has no input of a kind this request carried is told
/// as that, and the caller stops sending it. Any other one (a prompt too
/// long, a PDF the provider will not read) stays the failure it is: it says
/// nothing about the next request. The provider's words are not kept.
fn refused(error: LlmError, attachments: &[Attachment]) -> AttachmentError {
    let LlmError::Http(said) = &error else {
        return error.into();
    };
    let carries = |kind| attachments.iter().any(|a| a.kind() == kind);
    if carries(AttachmentKind::Picture) && refusal::says_no_image_input(said) {
        return AttachmentError::NotSupported(AttachmentKind::Picture);
    }
    if carries(AttachmentKind::Pdf) && refusal::says_no_pdf_input(said) {
        return AttachmentError::NotSupported(AttachmentKind::Pdf);
    }
    error.into()
}
