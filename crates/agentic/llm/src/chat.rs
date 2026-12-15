//! The adapters for the kernel chat port (domain R7): [`LlmClient`] as an
//! `agentic_core::llm::LlmChat`, and [`ProviderClientFactory`], which builds
//! one from a `ClientSpec` over the providers here. The composition root
//! (agentic-pipeline) hands the factory to a domain as a required value.

use std::sync::Arc;

use agentic_core::events::{DomainEvents, EventStream};
use agentic_core::llm::{
    ClientSpec, GenAiContext, InitialMessages, LlmCallGate, LlmCaller, LlmChat, LlmClientFactory,
    LlmError, LlmOutput, LlmVendor, ToolExecutor, ToolLoopConfig,
};
use agentic_core::tools::ToolDef;
use serde_json::Value;

use crate::{AnthropicProvider, LlmClient, OpenAiCompatProvider, OpenAiProvider};

#[async_trait::async_trait]
impl<Ev: DomainEvents> LlmChat<Ev> for LlmClient {
    async fn run_with_tools(
        &self,
        system: &str,
        initial: InitialMessages,
        tools: &[ToolDef],
        executor: ToolExecutor<'_>,
        events: &Option<EventStream<Ev>>,
        config: ToolLoopConfig,
    ) -> Result<LlmOutput, LlmError> {
        // bca: suppress(nargs) -- the LlmChat trait fixes this signature, the
        // one `LlmClient::run_with_tools` (baselined) already has
        LlmClient::run_with_tools(self, system, initial, tools, executor, events, config).await
    }

    async fn complete(&self, system: &str, user: &str) -> Result<String, LlmError> {
        LlmClient::complete(self, system, user).await
    }

    fn with_genai_context(&self, ctx: GenAiContext) -> Arc<dyn LlmChat<Ev>> {
        Arc::new(self.clone().with_genai_context(ctx))
    }

    fn build_resume_messages(
        &self,
        prior_messages: &[Value],
        question: &str,
        suggestions: &[String],
        answer: &str,
    ) -> Vec<Value> {
        LlmClient::build_resume_messages(self, prior_messages, question, suggestions, answer)
    }
}

/// Builds an [`LlmClient`] over the provider a [`ClientSpec`] names: the
/// kernel `LlmClientFactory` port's one adapter.
///
/// [`ProviderClientFactory::gated`] puts every client it builds behind a call
/// gate, as one caller ([`LlmClient::with_call_gate`]): how an agent run's
/// clients answer to the org's kill switch. [`Default`] builds ungated
/// clients, for a caller with no gate to hand (a test, the CLI).
#[derive(Clone, Default)]
pub struct ProviderClientFactory {
    gate: Option<(Arc<dyn LlmCallGate>, LlmCaller)>,
}

impl ProviderClientFactory {
    /// A factory whose clients ask `gate` before each provider request, as
    /// `caller`.
    pub fn gated(gate: Arc<dyn LlmCallGate>, caller: LlmCaller) -> Self {
        Self {
            gate: Some((gate, caller)),
        }
    }

    /// The client for `spec`, behind this factory's gate when it has one.
    pub fn client(&self, spec: &ClientSpec) -> LlmClient {
        let client = client_for_spec(spec);
        match &self.gate {
            Some((gate, caller)) => client.with_call_gate(gate.clone(), caller.clone()),
            None => client,
        }
    }
}

impl<Ev: DomainEvents> LlmClientFactory<Ev> for ProviderClientFactory {
    fn build(&self, spec: &ClientSpec) -> Arc<dyn LlmChat<Ev>> {
        Arc::new(self.client(spec))
    }
}

/// The [`LlmClient`] for `spec`: the vendor's provider with its key, model,
/// endpoint and headers, and the advisor (Anthropic only).
///
/// When `azure_deployment_id` and `azure_api_version` are both set and there
/// is a `base_url`, the model is Azure OpenAI: `OpenAiCompatProvider` with the
/// full Azure Chat Completions URL, whatever `vendor` says. Moved here from
/// `agentic_analytics::config` (domain R7) so the domain names no provider.
pub fn client_for_spec(spec: &ClientSpec) -> LlmClient {
    let ClientSpec {
        vendor,
        api_key,
        model,
        base_url,
        azure_deployment_id,
        azure_api_version,
        headers,
        advisor,
    } = spec;
    let (base_url, deployment, version) = (
        base_url.as_deref(),
        azure_deployment_id.as_deref(),
        azure_api_version.as_deref(),
    );
    let extra_headers = || headers.clone().unwrap_or_default();

    if let (Some(deployment_id), Some(api_version), Some(base)) = (deployment, version, base_url) {
        return LlmClient::with_provider(
            OpenAiCompatProvider::for_azure(api_key, model, base, deployment_id, api_version)
                .with_headers(extra_headers()),
        );
    }
    if deployment.is_some() && version.is_some() && base_url.is_none() {
        tracing::warn!(
            "Azure config has deployment_id and api_version set but no base_url; \
             falling back to standard OpenAI."
        );
    } else if deployment.is_some() != version.is_some() {
        tracing::warn!(
            "Azure config is incomplete: both azure_deployment_id and azure_api_version must \
             be set together. Falling back to standard OpenAI."
        );
    }
    match vendor {
        LlmVendor::Anthropic => {
            // `base_url` is a root; the provider appends `/messages`, exactly
            // as the OpenAI providers append `/responses` and
            // `/chat/completions`. Dropping it once sent a custom `api_url`
            // to api.anthropic.com.
            let mut provider = match base_url {
                Some(url) => AnthropicProvider::with_base_url(api_key, model, url),
                None => AnthropicProvider::new(api_key, model),
            };
            if let Some(advisor) = advisor {
                provider = provider.with_advisor(advisor.clone());
            }
            LlmClient::with_provider(provider.with_headers(extra_headers()))
        }
        LlmVendor::OpenAi => {
            let provider = match base_url {
                Some(url) => OpenAiProvider::with_base_url(api_key, model, url),
                None => OpenAiProvider::new(api_key, model),
            };
            LlmClient::with_provider(provider.with_headers(extra_headers()))
        }
        LlmVendor::OpenAiCompat => {
            let url = base_url.unwrap_or("http://localhost:11434/v1");
            LlmClient::with_provider(
                OpenAiCompatProvider::new(api_key, model, url).with_headers(extra_headers()),
            )
        }
    }
}
