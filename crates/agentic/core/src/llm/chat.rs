//! The chat port (domain R7): how a domain runs a one-shot completion against
//! a model without depending on the LLM clients.
//!
//! A domain asks a [`LlmClientFactory`] for an `Arc<dyn LlmChat>` from a
//! [`ClientSpec`]; `agentic-llm` implements both over `LlmClient`, and the
//! composition root hands the factory in as a required value. The inference
//! spans and the HTTP clients stay in `agentic-llm`. A tool loop is
//! [`crate::react`]'s, over an `Engine`.

use std::collections::HashMap;
use std::sync::Arc;

use super::{AdvisorConfig, LlmError, LlmVendor, ResolvedModelInfo};

/// A model a domain talks to.
#[async_trait::async_trait]
pub trait LlmChat: Send + Sync {
    /// A single-turn completion: the assistant's text.
    async fn complete(&self, system: &str, user: &str) -> Result<String, LlmError>;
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
pub trait LlmClientFactory: Send + Sync {
    fn build(&self, spec: &ClientSpec) -> Arc<dyn LlmChat>;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chat stand-in that answers every completion with its model name.
    struct Echo(String);

    #[async_trait::async_trait]
    impl LlmChat for Echo {
        async fn complete(&self, _system: &str, _user: &str) -> Result<String, LlmError> {
            Ok(self.0.clone())
        }
    }

    struct Factory;

    impl LlmClientFactory for Factory {
        fn build(&self, spec: &ClientSpec) -> Arc<dyn LlmChat> {
            Arc::new(Echo(spec.model.clone()))
        }
    }

    /// A domain holds the factory and the chat as trait objects and gets the
    /// model its spec named.
    #[tokio::test]
    async fn a_domain_builds_and_calls_a_chat_through_the_ports() {
        let factory: Arc<dyn LlmClientFactory> = Arc::new(Factory);
        let info = ResolvedModelInfo {
            model: "m".into(),
            vendor: LlmVendor::Anthropic,
            api_key: None,
            base_url: None,
            azure_deployment_id: None,
            azure_api_version: None,
            headers: None,
        };
        let chat = factory.build(&ClientSpec::from_model_info(&info));
        assert_eq!(chat.complete("s", "u").await.unwrap(), "m");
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
}
