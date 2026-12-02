//! The chat port (domain R7): how a domain runs a tool loop or a one-shot
//! completion against a model without depending on the LLM clients.
//!
//! The analytics domain used to build `agentic_llm::LlmClient` itself, which
//! meant naming the concrete providers (and so `reqwest`) from a domain. It
//! now asks a [`LlmClientFactory`] for an `Arc<dyn LlmChat<Ev>>` from a
//! [`ClientSpec`]; `agentic-llm` implements both over `LlmClient`, and the
//! composition root hands the factory in as a required value. The tool loop,
//! the inference spans and the HTTP clients stay in `agentic-llm`.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::{Value, json};

use super::{AdvisorConfig, GenAiContext, InitialMessages, LlmError, LlmOutput, LlmVendor};
use super::{ResolvedModelInfo, ToolLoopConfig};
use crate::events::{DomainEvents, EventStream};
use crate::tools::{ToolDef, ToolError, ToolOutput};

/// What a tool call's executor returns: the tool's output, or why it failed.
pub type ToolFuture = Pin<Box<dyn Future<Output = Result<Box<dyn ToolOutput>, ToolError>> + Send>>;

/// The caller's tool executor, boxed so [`LlmChat`] stays object-safe: given a
/// tool's name and its arguments, the future of its result. Catalog-only tools
/// wrap a synchronous result in `Box::pin(async move { .. })`.
pub type ToolExecutor<'a> = Box<dyn FnMut(String, Value) -> ToolFuture + Send + 'a>;

/// A model a domain talks to, for events of type `Ev`.
#[async_trait::async_trait]
pub trait LlmChat<Ev: DomainEvents>: Send + Sync {
    /// Run the tool-use loop: call the model, run each tool it asks for
    /// through `executor`, feed the results back, until it answers without a
    /// tool call (or a limit in `config` is reached). Progress goes to
    /// `events`.
    async fn run_with_tools(
        &self,
        system: &str,
        initial: InitialMessages,
        tools: &[ToolDef],
        executor: ToolExecutor<'_>,
        events: &Option<EventStream<Ev>>,
        config: ToolLoopConfig,
    ) -> Result<LlmOutput, LlmError>;

    /// A single-turn completion: the assistant's text.
    async fn complete(&self, system: &str, user: &str) -> Result<String, LlmError>;

    /// This chat, with `ctx` stamped on every inference span it opens.
    fn with_genai_context(&self, ctx: GenAiContext) -> Arc<dyn LlmChat<Ev>>;

    /// The history to resume a tool loop suspended on `ask_user`: the prior
    /// messages with the user's `answer` appended as the tool results, in the
    /// provider's wire shape (hence a method, not a free function).
    fn build_resume_messages(
        &self,
        prior_messages: &[Value],
        question: &str,
        suggestions: &[String],
        answer: &str,
    ) -> Vec<Value>;
}

/// The history to resume after a `MaxTokensReached` or
/// `MaxToolRoundsReached` suspension: the prior messages plus a user
/// "please continue". Provider-neutral, so a free function.
pub fn build_continue_messages(prior_messages: &[Value]) -> Vec<Value> {
    let mut msgs = prior_messages.to_vec();
    msgs.push(json!({"role": "user", "content": "Please continue."}));
    msgs
}

/// Everything a [`LlmClientFactory`] needs to build a client: the resolved
/// vendor, key, model and endpoint, plus the advisor (Anthropic only).
#[derive(Debug, Clone, PartialEq)]
pub struct ClientSpec {
    pub vendor: LlmVendor,
    pub api_key: String,
    pub model: String,
    pub base_url: Option<String>,
    /// Both set: Azure OpenAI, whatever `vendor` says.
    pub azure_deployment_id: Option<String>,
    pub azure_api_version: Option<String>,
    /// Extra request headers, already resolved to literal values.
    pub headers: Option<HashMap<String, String>>,
    pub advisor: Option<AdvisorConfig>,
}

impl ClientSpec {
    /// The spec for a resolved model, with no advisor.
    pub fn from_model_info(info: &ResolvedModelInfo) -> Self {
        Self {
            vendor: info.vendor.clone(),
            api_key: info.api_key.clone().unwrap_or_default(),
            model: info.model.clone(),
            base_url: info.base_url.clone(),
            azure_deployment_id: info.azure_deployment_id.clone(),
            azure_api_version: info.azure_api_version.clone(),
            headers: info.headers.clone(),
            advisor: None,
        }
    }
}

/// Builds the chat a [`ClientSpec`] names. Implemented in `agentic-llm` over
/// its providers and handed to the domain by the composition root as a
/// required value.
pub trait LlmClientFactory<Ev: DomainEvents>: Send + Sync {
    fn build(&self, spec: &ClientSpec) -> Arc<dyn LlmChat<Ev>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chat stand-in that answers every completion with its model name.
    struct Echo(String);

    #[async_trait::async_trait]
    impl LlmChat<()> for Echo {
        async fn run_with_tools(
            &self,
            _system: &str,
            _initial: InitialMessages,
            _tools: &[ToolDef],
            _executor: ToolExecutor<'_>,
            _events: &Option<EventStream<()>>,
            _config: ToolLoopConfig,
        ) -> Result<LlmOutput, LlmError> {
            // bca: suppress(nargs) -- the LlmChat trait fixes this signature
            Err(LlmError::Parse("not scripted".into()))
        }

        async fn complete(&self, _system: &str, _user: &str) -> Result<String, LlmError> {
            Ok(self.0.clone())
        }

        fn with_genai_context(&self, _ctx: GenAiContext) -> Arc<dyn LlmChat<()>> {
            Arc::new(Echo(self.0.clone()))
        }

        fn build_resume_messages(
            &self,
            prior: &[Value],
            _question: &str,
            _suggestions: &[String],
            answer: &str,
        ) -> Vec<Value> {
            let mut msgs = prior.to_vec();
            msgs.push(json!({ "answer": answer }));
            msgs
        }
    }

    struct Factory;

    impl LlmClientFactory<()> for Factory {
        fn build(&self, spec: &ClientSpec) -> Arc<dyn LlmChat<()>> {
            Arc::new(Echo(spec.model.clone()))
        }
    }

    /// A domain holds the factory and the chat as trait objects and gets the
    /// model its spec named.
    #[tokio::test]
    async fn a_domain_builds_and_calls_a_chat_through_the_ports() {
        let factory: Arc<dyn LlmClientFactory<()>> = Arc::new(Factory);
        let info = ResolvedModelInfo {
            model: "m".into(),
            vendor: LlmVendor::Anthropic,
            api_key: None,
            base_url: None,
            azure_deployment_id: None,
            azure_api_version: None,
            headers: None,
        };
        let chat = factory
            .build(&ClientSpec::from_model_info(&info))
            .with_genai_context(GenAiContext::default());
        assert_eq!(chat.complete("s", "u").await.unwrap(), "m");
        assert_eq!(chat.build_resume_messages(&[], "q", &[], "a").len(), 1);
    }

    /// A missing key becomes the empty string the providers send.
    #[test]
    fn a_spec_from_model_info_carries_every_field() {
        let info = ResolvedModelInfo {
            model: "m".into(),
            vendor: LlmVendor::OpenAiCompat,
            api_key: None,
            base_url: Some("http://x".into()),
            azure_deployment_id: Some("d".into()),
            azure_api_version: Some("v".into()),
            headers: None,
        };
        let spec = ClientSpec::from_model_info(&info);
        assert_eq!(spec.api_key, "");
        assert_eq!(spec.base_url.as_deref(), Some("http://x"));
        assert_eq!(spec.azure_api_version.as_deref(), Some("v"));
        assert!(spec.advisor.is_none());
    }

    /// Continue appends exactly one user turn.
    #[test]
    fn continue_appends_one_user_turn() {
        let msgs = build_continue_messages(&[json!({"role": "assistant"})]);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[1]["role"], "user");
    }
}
