//! [`build_llm_client`]: the client for a resolved model, dispatching on its
//! vendor. In `agentic-llm` since domain R5 (from `agentic-ports`' platform
//! module, which dissolved): it names the providers, so it lives beside them.
//! Since domain R7 it is [`crate::client_for_spec`] over the model's spec, the
//! one place a vendor picks its provider.

use agentic_core::llm::ClientSpec;

use crate::{LlmClient, ResolvedModelInfo};

/// Build an [`LlmClient`] from a [`ResolvedModelInfo`], dispatching on vendor
/// (no advisor).
///
/// Azure OpenAI models are detected via `azure_deployment_id` / `azure_api_version`
/// and routed to `OpenAiCompatProvider` (Chat Completions) with the correct
/// deployment URL, bypassing the Responses API used by `OpenAiProvider`.
pub fn build_llm_client(info: &ResolvedModelInfo) -> LlmClient {
    crate::client_for_spec(&ClientSpec::from_model_info(info))
}
