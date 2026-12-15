//! The model clients of an agent run, behind its platform's call gate (G3).
//!
//! Every client a run here builds, the analytics FSM's (through the factory),
//! the react engine's and the memory merge's, asks the platform's gate
//! (`ProjectContext::llm_call_gate`) before each provider request, as
//! `LlmCallSource::AgentRun` for the platform's workspace. The gate refuses a
//! call when an operator has stopped the org's model calls
//! (`pause_llm_calls`), and writes no usage row for a run: the run's own
//! `llm_end` events are its record. A platform with no gate (a test fake)
//! builds ungated clients.

use agentic_core::llm::{ClientSpec, LlmCallSource, LlmCaller};
use agentic_llm::{LlmClient, ProviderClientFactory};

use crate::platform::PlatformContext;

/// Who a run on `platform` calls a model as.
fn caller(platform: &dyn PlatformContext) -> LlmCaller {
    LlmCaller {
        workspace_id: platform.workspace_id(),
        source: LlmCallSource::AgentRun,
    }
}

/// The factory a run's analytics solver builds its clients with.
pub(crate) fn client_factory(platform: &dyn PlatformContext) -> ProviderClientFactory {
    match platform.llm_call_gate() {
        Some(gate) => ProviderClientFactory::gated(gate, caller(platform)),
        None => ProviderClientFactory::default(),
    }
}

/// [`client_factory`], shared, as an analytics run's parameters hold it.
pub(crate) fn shared_factory(
    platform: &std::sync::Arc<dyn PlatformContext>,
) -> std::sync::Arc<ProviderClientFactory> {
    std::sync::Arc::new(client_factory(platform.as_ref()))
}

/// The client for `spec`, for a run on `platform`.
pub(crate) fn client(platform: &dyn PlatformContext, spec: &ClientSpec) -> LlmClient {
    client_factory(platform).client(spec)
}

#[cfg(test)]
#[path = "run_llm_tests.rs"]
mod tests;
