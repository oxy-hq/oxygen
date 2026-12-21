//! A workspace's model for one completion, with no tools and no streaming:
//! [`prepare_one_shot`](crate::one_shot::prepare_one_shot) resolves it once,
//! [`OneShotCompleter`](crate::one_shot::OneShotCompleter) runs it. A
//! host crate that builds no provider itself reaches a workspace's model this
//! way (`oxy-api-eval`'s judge, `oxy-api-custom-apps`' advisory notes on a
//! build's checks); a user message that carries pictures is `images`'.
//!
//! In `agentic-llm` since domain R5 (from `agentic-ports`, which dissolved):
//! it builds a client, so it belongs with the providers, and it asks the
//! kernel's [`ModelResolver`] rather than the whole platform handle.

mod images;
mod request;

pub use images::OneShotImageError;
pub use request::{
    OneShotAnswer, OneShotAttachmentError, OneShotAttachmentRequest, OneShotError, OneShotRequest,
};

use crate::{GenAiContext, LlmClient, ModelResolver, build_llm_client};

/// A prepared one-shot completer: a resolved workspace model with its client
/// already built, reusable across many `system` + `user` completions (no tools,
/// no streaming). Resolve once via [`prepare_one_shot`], then `complete` per
/// call — cloning is cheap (the inner [`LlmClient`] is `Arc`-backed).
///
/// A user message that carries pictures goes through
/// [`OneShotCompleter::complete_with_images`] (`images`).
#[derive(Clone)]
pub struct OneShotCompleter {
    client: LlmClient,
    model: String,
}

impl OneShotCompleter {
    /// The resolved model name (e.g. `"claude-opus-4-8"`), for reporting
    /// which model judged.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Run a single completion. Returns the model's text, or a message
    /// describing why the call failed.
    pub async fn complete(&self, system: &str, user: &str) -> Result<String, String> {
        self.client
            .complete(system, user)
            .await
            .map_err(|e| e.to_string())
    }
}

/// Resolve a workspace model (explicit `model_ref`, else the project default)
/// and build a reusable [`OneShotCompleter`]. This is how hosts (e.g. the eval
/// judge) reach the agentic LLM stack for a non-streaming completion instead
/// of building a client themselves; `agent_name` labels the genai/tracing spans,
/// and `workspace_id` (the nil id for none) names the workspace on them.
///
/// An explicit-but-unknown model is an error, not a silent fallback to the
/// default — matching the pre-migration judge, so a misconfigured `judge_model`
/// (a typo, or an as-yet-unsupported vendor) fails loud rather than scoring on a
/// different model.
pub async fn prepare_one_shot<R: ModelResolver + ?Sized>(
    ctx: &R,
    workspace_id: uuid::Uuid,
    model_ref: Option<&str>,
    agent_name: &str,
) -> Result<OneShotCompleter, String> {
    let info = match model_ref {
        Some(name) => ctx.resolve_model(Some(name), false).await.ok_or_else(|| {
            format!("LLM model '{name}' could not be resolved from project config")
        })?,
        None => ctx
            .resolve_model(None, false)
            .await
            .ok_or_else(|| "no default LLM model configured".to_string())?,
    };
    let genai = GenAiContext {
        agent_name: Some(agent_name.to_string()),
        workspace_id: Some(workspace_id)
            .filter(|id| !id.is_nil())
            .map(|id| id.to_string()),
        ..Default::default()
    };
    Ok(OneShotCompleter {
        client: build_llm_client(&info).with_genai_context(genai),
        model: info.model.clone(),
    })
}
