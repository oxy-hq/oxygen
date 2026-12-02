//! Model configuration schema types for every supported LLM vendor.
//!
//! These are the parsed shape of a `model:` block in `config.yml` — the YAML
//! wire contract and the source of the generated JSON schema. They live here,
//! not in the per-vendor provider crates, so `oxy-llm` owns the config
//! vocabulary independently of the runtime provider clients (which are being
//! consolidated onto `agentic-llm`). Moved verbatim from
//! `oxy-{openai,anthropic,gemini,ollama}/src/config.rs` — field order, serde
//! attributes and derives are preserved so the schema is byte-identical.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Header value that can be either a direct string or an environment variable reference.
/// Used in model configurations to specify custom HTTP headers.
#[derive(Serialize, Deserialize, Debug, JsonSchema, Clone)]
#[serde(untagged)]
pub enum HeaderValue {
    /// Direct header value
    Direct(String),
    /// Header value from environment variable
    EnvVar {
        /// Environment variable name containing the header value
        #[serde(rename = "env_var")]
        env_var: String,
    },
}

impl HeaderValue {
    /// Get the env var name if this is an EnvVar variant
    pub fn env_var_name(&self) -> Option<&str> {
        match self {
            HeaderValue::EnvVar { env_var } => Some(env_var),
            HeaderValue::Direct(_) => None,
        }
    }

    /// Get the direct value if this is a Direct variant
    pub fn direct_value(&self) -> Option<&str> {
        match self {
            HeaderValue::Direct(value) => Some(value),
            HeaderValue::EnvVar { .. } => None,
        }
    }
}

/// Azure OpenAI deployment configuration
#[derive(Deserialize, Debug, Clone, Serialize, JsonSchema)]
pub struct AzureModel {
    pub azure_deployment_id: String,
    pub azure_api_version: String,
}

// Every `Option` field of `OpenAIModelConfig` and `AnthropicModelConfig`
// carries `skip_serializing_if = "Option::is_none"`: an unset field is left
// out of the serialized form rather than written as `null`. This was
// `serde_with::skip_serializing_none`, spelled out per field so oxy-config
// can sit in the kernel; `configs_tests.rs` pins the serialized bytes.

/// Default OpenAI API URL.
pub const OPENAI_API_URL: &str = "https://api.openai.com/v1";

/// Returns the default OpenAI API URL for serde defaults.
pub fn default_openai_api_url() -> Option<String> {
    Some(OPENAI_API_URL.to_string())
}

/// Default Anthropic API URL (used for `AnthropicModelConfig`'s serde default).
pub const ANTHROPIC_API_URL: &str = "https://api.anthropic.com/v1";

/// Returns the default Anthropic API URL for serde defaults.
pub fn default_anthropic_api_url() -> Option<String> {
    Some(ANTHROPIC_API_URL.to_string())
}

#[derive(Deserialize, Debug, Clone, Serialize, JsonSchema)]
pub struct OpenAIModelConfig {
    pub name: String,
    pub model_ref: String,
    pub key_var: String,
    #[serde(
        default = "default_openai_api_url",
        skip_serializing_if = "Option::is_none"
    )]
    pub api_url: Option<String>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub azure: Option<AzureModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<HashMap<String, HeaderValue>>,
}

impl OpenAIModelConfig {
    /// Get the user-defined name for this model configuration
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Get the underlying model name/reference used by the LLM provider
    pub fn model_name(&self) -> &str {
        &self.model_ref
    }

    /// Get the key variable name for API key resolution
    pub fn key_var(&self) -> Option<&str> {
        Some(&self.key_var)
    }

    /// Get the custom headers (if any)
    pub fn headers(&self) -> Option<&HashMap<String, HeaderValue>> {
        self.headers.as_ref()
    }
}

#[derive(Deserialize, Debug, Clone, Serialize, JsonSchema)]
pub struct AnthropicModelConfig {
    pub name: String,
    pub model_ref: String,
    pub key_var: String,
    #[serde(
        default = "default_anthropic_api_url",
        skip_serializing_if = "Option::is_none"
    )]
    pub api_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<HashMap<String, HeaderValue>>,
}

impl AnthropicModelConfig {
    /// Get the user-defined name for this model configuration
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Get the underlying model name/reference used by the LLM provider
    pub fn model_name(&self) -> &str {
        &self.model_ref
    }

    /// Get the key variable name for API key resolution
    pub fn key_var(&self) -> Option<&str> {
        Some(&self.key_var)
    }

    /// Get the custom headers (if any)
    pub fn headers(&self) -> Option<&HashMap<String, HeaderValue>> {
        self.headers.as_ref()
    }
}

#[derive(Deserialize, Debug, Clone, Serialize, JsonSchema)]
pub struct GeminiModelConfig {
    pub name: String,
    pub model_ref: String,
    pub key_var: String,
}

impl GeminiModelConfig {
    /// Get the user-defined name for this model configuration
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Get the underlying model name/reference used by the LLM provider
    pub fn model_name(&self) -> &str {
        &self.model_ref
    }

    /// Get the key variable name for API key resolution
    pub fn key_var(&self) -> Option<&str> {
        Some(&self.key_var)
    }
}

#[derive(Deserialize, Debug, Clone, Serialize, JsonSchema)]
pub struct OllamaModelConfig {
    pub name: String,
    pub model_ref: String,
    pub api_key: String,
    pub api_url: String,
}

impl OllamaModelConfig {
    /// Get the user-defined name for this model configuration
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Get the underlying model name/reference used by the LLM provider
    pub fn model_name(&self) -> &str {
        &self.model_ref
    }

    /// Get the key variable name for API key resolution (Ollama doesn't use key_var)
    pub fn key_var(&self) -> Option<&str> {
        None
    }
}

#[cfg(test)]
#[path = "configs_tests.rs"]
mod tests;
