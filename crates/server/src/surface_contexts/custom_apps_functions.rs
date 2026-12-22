//! `oxy-api-custom-apps-functions`' port
//! [`SandboxCompanies`](oxy_custom_apps_host::host::SandboxCompanies)
//! over the previews registry: the QuickBooks sandbox companies a
//! provider-sandbox `ctx.fetch` may reach are the realm ids of the workspace's
//! registered preview sources (`oxy_previews::sources`).

use std::sync::Arc;

use agentic_core::llm::{ResponseSchema, StopReason};
use agentic_llm::one_shot::{
    OneShotAnswer, OneShotAttachmentError, OneShotAttachmentRequest, OneShotError, OneShotRequest,
    prepare_one_shot,
};
use agentic_llm::{Attachment, AttachmentKind, ImageInput, ImageMediaType, PdfInput};
use oxy_custom_apps_host::host::{
    FunctionLlm, LlmAnswer, LlmAttachment, LlmAttachmentKind, LlmCall, LlmFailure, LlmSession,
    SandboxCompanies,
};
use oxy_workspace_runtime::driver_ctx::{RequesterBaseError, build_requester_base_ctx};
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use sea_orm::{DatabaseConnection, EntityTrait};
use uuid::Uuid;

/// [`SandboxCompanies`] over `workspace_preview_sources`.
pub struct SandboxCompaniesAdapter;

impl SandboxCompaniesAdapter {
    /// The port.
    pub fn port() -> Arc<dyn SandboxCompanies> {
        Arc::new(Self)
    }
}

#[async_trait::async_trait]
impl SandboxCompanies for SandboxCompaniesAdapter {
    async fn registered(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<Vec<String>, String> {
        oxy_previews::sources::list(db, workspace_id)
            .await
            .map(|items| items.into_iter().map(|i| i.overrides.realm_id).collect())
            .map_err(|e| e.to_string())
    }
}

/// [`FunctionLlm`] over the workspace runtime and `agentic_llm`'s one-shot
/// completion: opens the app's workspace as the build checks do, resolves its
/// model and makes the call with nothing of the prompt or answer recorded.
pub struct FunctionLlmAdapter {
    host: RuntimeHost,
}

impl FunctionLlmAdapter {
    /// The port over the runtime host the workspace contexts are built with.
    pub fn port(host: RuntimeHost) -> Arc<dyn FunctionLlm> {
        Arc::new(Self { host })
    }
}

/// The wire word of a stop reason, as the SDK's `stopReason` spells it.
fn stop_reason_word(reason: &StopReason) -> &'static str {
    match reason {
        StopReason::EndTurn => "end_turn",
        StopReason::MaxTokens => "max_tokens",
        StopReason::ToolUse => "tool_use",
        StopReason::PauseTurn => "pause_turn",
    }
}

/// Why a model could not be had, in words safe to show the function.
fn no_such_model(model: Option<&str>) -> LlmFailure {
    LlmFailure::ModelNotFound(match model {
        Some(name) => format!("the workspace has no model named `{name}`"),
        None => "the workspace has no default model configured".to_string(),
    })
}

/// The failure a caller sees: the class only, never the provider's words.
fn failure_of(error: &OneShotError) -> LlmFailure {
    LlmFailure::Failed { class: error.class }
}

/// The failure of a call that carried attachments, as the port tells it.
fn attachment_failure_of(error: &OneShotAttachmentError) -> LlmFailure {
    match error {
        OneShotAttachmentError::NotSupported(AttachmentKind::Pdf) => {
            LlmFailure::AttachmentNotSupported(LlmAttachmentKind::Pdf)
        }
        OneShotAttachmentError::NotSupported(AttachmentKind::Picture) => {
            LlmFailure::AttachmentNotSupported(LlmAttachmentKind::Picture)
        }
        OneShotAttachmentError::LimitExceeded(why) | OneShotAttachmentError::SchemaRefused(why) => {
            LlmFailure::BadRequest(why.clone())
        }
        OneShotAttachmentError::Failed(error) => failure_of(error),
    }
}

/// What a log line says of a failed call: a class or a label, never the
/// provider's words.
fn attachment_label(error: &OneShotAttachmentError) -> String {
    match error {
        OneShotAttachmentError::Failed(e) => e.class.to_string(),
        OneShotAttachmentError::NotSupported(kind) => format!("{}_not_supported", kind.plural()),
        OneShotAttachmentError::LimitExceeded(_) => "limit_exceeded".to_string(),
        OneShotAttachmentError::SchemaRefused(_) => "schema_refused".to_string(),
    }
}

/// The model layer's attachment for one the host read: its kind was decided
/// from the bytes, so the media type is one of the five the host names.
fn attachment_of(attachment: LlmAttachment) -> Attachment {
    let media_type = match attachment.media_type {
        "image/png" => ImageMediaType::Png,
        "image/jpeg" => ImageMediaType::Jpeg,
        "image/gif" => ImageMediaType::Gif,
        "image/webp" => ImageMediaType::Webp,
        _ => {
            let pdf = PdfInput::new(attachment.bytes);
            return Attachment::Pdf(match attachment.title {
                Some(title) => pdf.titled(title),
                None => pdf,
            });
        }
    };
    Attachment::Image(ImageInput::new(media_type, attachment.bytes))
}

fn answer_of(model: &str, answer: OneShotAnswer) -> LlmAnswer {
    let usage = &answer.usage;
    LlmAnswer {
        model: model.to_string(),
        stop_reason: stop_reason_word(&usage.stop_reason),
        input_tokens: usage.input_tokens as u64,
        output_tokens: usage.output_tokens as u64,
        cache_read_tokens: usage.cache_read_input_tokens as u64,
        cache_write_tokens: usage.cache_creation_input_tokens as u64,
        text: answer.text,
    }
}

/// One invocation's way to the workspace's model: the context built once, the
/// model resolved per call (each call names its own model and caller).
struct FunctionLlmSession {
    ctx: OxyProjectContext,
}

/// What the requester-base builder's refusals mean to a function: either way
/// the platform could not build the workspace's context, so the call is
/// unavailable, not a model the caller got wrong.
fn unavailable_of(_refusal: RequesterBaseError) -> LlmFailure {
    LlmFailure::Unavailable
}

#[async_trait::async_trait]
impl FunctionLlm for FunctionLlmAdapter {
    async fn open(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<Arc<dyn LlmSession>, LlmFailure> {
        // The context a model call needs is the promoted revision's config and
        // secrets, not the compiled semantic scan `build_workspace_ctx` also
        // resolves (a tempdir, a health warning, a lazy compile).
        let path: Option<String> = match entity::workspaces::Entity::find_by_id(workspace_id)
            .one(db)
            .await
        {
            Ok(Some(row)) => row.path,
            Ok(None) => None,
            Err(e) => {
                tracing::warn!(%workspace_id, error = %e, "ctx.llm.complete: workspace lookup failed");
                None
            }
        };
        let Some(path) = path else {
            return Err(LlmFailure::Unavailable);
        };
        let ctx = build_requester_base_ctx(workspace_id, &path, db, &self.host)
            .await
            .map_err(|refusal| {
                tracing::warn!(%workspace_id, ?refusal, "ctx.llm.complete: workspace context not built");
                unavailable_of(refusal)
            })?;
        Ok(Arc::new(FunctionLlmSession { ctx }))
    }
}

#[async_trait::async_trait]
impl LlmSession for FunctionLlmSession {
    async fn complete(&self, call: LlmCall) -> Result<LlmAnswer, LlmFailure> {
        let ctx = &self.ctx;
        let workspace_id = agentic_runtime::platform::ProjectContext::workspace_id(ctx);
        let completer =
            prepare_one_shot(ctx, workspace_id, call.model.as_deref(), &call.agent_name)
                .await
                .map_err(|_| no_such_model(call.model.as_deref()))?;
        let schema = call.schema.map(|schema| ResponseSchema {
            name: "answer".to_string(),
            schema,
        });
        let request = OneShotRequest {
            system: &call.system,
            user: &call.text,
            schema: schema.as_ref(),
            max_tokens: Some(call.max_tokens),
            private: true,
        };
        let attachments: Vec<Attachment> =
            call.attachments.into_iter().map(attachment_of).collect();
        let asked = OneShotAttachmentRequest {
            request,
            attachments: &attachments,
        };
        match completer.complete_with_attachments(&asked).await {
            Ok(answer) => Ok(answer_of(completer.model(), answer)),
            Err(error) => {
                // The class only: the provider's message may quote the prompt.
                tracing::warn!(
                    error = %attachment_label(&error),
                    "ctx.llm.complete: the model call failed"
                );
                Err(attachment_failure_of(&error))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentic_core::llm::Usage;

    #[test]
    fn every_stop_reason_has_its_wire_word() {
        assert_eq!(stop_reason_word(&StopReason::EndTurn), "end_turn");
        assert_eq!(stop_reason_word(&StopReason::MaxTokens), "max_tokens");
        assert_eq!(stop_reason_word(&StopReason::ToolUse), "tool_use");
        assert_eq!(stop_reason_word(&StopReason::PauseTurn), "pause_turn");
    }

    #[test]
    fn a_missing_model_is_told_by_name_or_as_no_default() {
        let LlmFailure::ModelNotFound(named) = no_such_model(Some("claude-x")) else {
            panic!("expected ModelNotFound");
        };
        assert_eq!(named, "the workspace has no model named `claude-x`");
        let LlmFailure::ModelNotFound(none) = no_such_model(None) else {
            panic!("expected ModelNotFound");
        };
        assert_eq!(none, "the workspace has no default model configured");
    }

    #[test]
    fn either_context_refusal_is_the_platforms_unavailable() {
        for refusal in [RequesterBaseError::NotCompiled, RequesterBaseError::Build] {
            assert!(matches!(unavailable_of(refusal), LlmFailure::Unavailable));
        }
    }

    #[test]
    fn a_failure_keeps_the_class_and_drops_the_providers_words() {
        let error = OneShotError {
            class: "rate_limit",
            message: "quota exceeded for prompt: my secret invoice".into(),
        };
        let LlmFailure::Failed { class } = failure_of(&error) else {
            panic!("expected Failed");
        };
        assert_eq!(class, "rate_limit");
    }

    #[test]
    fn an_answer_carries_usage_as_u64_and_the_stop_reason() {
        let usage = Usage {
            input_tokens: 7,
            output_tokens: 3,
            cache_creation_input_tokens: 2,
            cache_read_input_tokens: 5,
            stop_reason: StopReason::MaxTokens,
            ..Default::default()
        };
        let answer = answer_of(
            "m",
            OneShotAnswer {
                text: "hi".into(),
                usage,
            },
        );
        assert_eq!(answer.text, "hi");
        assert_eq!(answer.model, "m");
        assert_eq!(answer.stop_reason, "max_tokens");
        assert_eq!((answer.input_tokens, answer.output_tokens), (7, 3));
        assert_eq!(
            (answer.cache_read_tokens, answer.cache_write_tokens),
            (5, 2)
        );
    }

    #[test]
    fn a_read_attachment_becomes_the_model_layers_by_its_media_type() {
        let held = |media_type, title: Option<&str>| LlmAttachment {
            kind: LlmAttachmentKind::Picture,
            media_type,
            bytes: vec![1, 2, 3],
            title: title.map(str::to_string),
        };
        for (mime, want) in [
            ("image/png", ImageMediaType::Png),
            ("image/jpeg", ImageMediaType::Jpeg),
            ("image/gif", ImageMediaType::Gif),
            ("image/webp", ImageMediaType::Webp),
        ] {
            let Attachment::Image(image) = attachment_of(held(mime, None)) else {
                panic!("{mime} is a picture");
            };
            assert_eq!(image.media_type(), want);
            assert_eq!(image.byte_len(), 3);
        }
        let Attachment::Pdf(pdf) = attachment_of(held("application/pdf", Some("Invoice"))) else {
            panic!("a PDF");
        };
        assert_eq!(pdf.title(), Some("Invoice"));
    }

    #[test]
    fn every_attachment_failure_has_its_label_and_no_provider_words() {
        assert!(matches!(
            attachment_failure_of(&OneShotAttachmentError::NotSupported(AttachmentKind::Pdf)),
            LlmFailure::AttachmentNotSupported(LlmAttachmentKind::Pdf)
        ));
        assert!(matches!(
            attachment_failure_of(&OneShotAttachmentError::NotSupported(
                AttachmentKind::Picture
            )),
            LlmFailure::AttachmentNotSupported(LlmAttachmentKind::Picture)
        ));
        let LlmFailure::BadRequest(why) =
            attachment_failure_of(&OneShotAttachmentError::LimitExceeded("past 50".into()))
        else {
            panic!("a bound");
        };
        assert_eq!(why, "past 50");
        let refused = OneShotAttachmentError::SchemaRefused(
            "the response schema is not accepted by this workspace's model (OpenAI strict \
             mode): 'schema': property 'packNote' is not in 'required'"
                .into(),
        );
        let LlmFailure::BadRequest(why) = attachment_failure_of(&refused) else {
            panic!("a refused schema is a bad request");
        };
        assert!(why.contains("'packNote'"), "{why}");
        assert_eq!(attachment_label(&refused), "schema_refused");
        let failed = OneShotAttachmentError::Failed(OneShotError {
            class: "http",
            message: "the prompt said secret".into(),
        });
        let LlmFailure::Failed { class } = attachment_failure_of(&failed) else {
            panic!("a failure");
        };
        assert_eq!(class, "http");
        assert!(!attachment_label(&failed).contains("secret"));
    }
}
