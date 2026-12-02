//! The LLM contract this domain speaks: `agentic_core::llm`, re-exported so
//! `crate::llm::*` imports keep working.
//!
//! Since domain R7 the domain names no client: it asks the
//! [`LlmClientFactory`] the composition root hands it for a chat
//! (`agentic_llm::ProviderClientFactory` in production) and holds it as an
//! [`AnalyticsChat`].

use std::sync::Arc;

pub use agentic_core::llm::*;

use agentic_core::events::EventStream;
use agentic_core::tools::ToolDef;
use serde_json::Value;

use crate::events::AnalyticsEvent;

/// Builds a chat from a [`ClientSpec`]: a required value the composition root
/// passes to the solver build and the pipeline params.
pub type AnalyticsChatFactory = Arc<dyn LlmClientFactory<AnalyticsEvent>>;

/// The chat every analytics state talks to: the kernel [`LlmChat`] port for
/// [`AnalyticsEvent`], with the tool loop taking a plain closure (boxed here)
/// as `LlmClient::run_with_tools` did.
#[derive(Clone)]
pub struct AnalyticsChat(Arc<dyn LlmChat<AnalyticsEvent>>);

impl AnalyticsChat {
    pub fn new(chat: Arc<dyn LlmChat<AnalyticsEvent>>) -> Self {
        Self(chat)
    }

    /// [`LlmChat::run_with_tools`], with `executor` boxed into the port's
    /// [`ToolExecutor`]. The bound gives the closure its signature, so the
    /// body's `Box::pin(async move ..)` coerces to [`ToolFuture`].
    pub async fn run_with_tools<F>(
        &self,
        system: &str,
        initial: impl Into<InitialMessages>,
        tools: &[ToolDef],
        executor: F,
        events: &Option<EventStream<AnalyticsEvent>>,
        config: ToolLoopConfig,
    ) -> Result<LlmOutput, LlmError>
    where
        F: FnMut(String, Value) -> ToolFuture + Send,
    {
        // bca: suppress(nargs) -- mirrors the LlmChat port and the call sites' shape
        let executor: ToolExecutor<'_> = Box::new(executor);
        self.0
            .run_with_tools(system, initial.into(), tools, executor, events, config)
            .await
    }

    /// [`LlmChat::complete`].
    pub async fn complete(&self, system: &str, user: &str) -> Result<String, LlmError> {
        self.0.complete(system, user).await
    }

    /// This chat with `ctx` stamped on its spans ([`LlmChat::with_genai_context`]).
    pub fn with_genai_context(&self, ctx: GenAiContext) -> Self {
        Self(self.0.with_genai_context(ctx))
    }

    /// [`LlmChat::build_resume_messages`].
    pub fn build_resume_messages(
        &self,
        prior_messages: &[Value],
        question: &str,
        suggestions: &[String],
        answer: &str,
    ) -> Vec<Value> {
        self.0
            .build_resume_messages(prior_messages, question, suggestions, answer)
    }
}

/// The provider-backed client, for this crate's own tests (a dev-dependency).
#[cfg(test)]
pub use agentic_llm::{LlmClient, ProviderClientFactory};

#[cfg(test)]
impl From<LlmClient> for AnalyticsChat {
    fn from(client: LlmClient) -> Self {
        Self(Arc::new(client))
    }
}
