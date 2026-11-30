//! LLM model configuration types: the config schema for every supported
//! vendor — [`OpenAIModelConfig`], [`AnthropicModelConfig`],
//! [`GeminiModelConfig`], [`OllamaModelConfig`] (the `model:` YAML wire
//! contract) — plus the unified [`Model`] enum that composes them.
//!
//! This was the `oxy-llm` crate until depth G1 (wave G, G-DESIGN F6): its
//! schema types moved here, beside the config model that names them, and its
//! API-key validation moved to `oxy-api-tenancy`, its one caller.

mod configs;
mod model;
mod traits;

pub use model::{
    AnthropicModelConfig, AzureModel, GeminiModelConfig, HeaderValue, Model, OPENAI_API_URL,
    OllamaModelConfig, OpenAIModelConfig, default_openai_api_url,
};

pub use traits::ModelConfig;

// Default Anthropic API URL function (kept as a public entry point).
pub use configs::default_anthropic_api_url;

/// Anthropic's default API base URL, which the key-validation probes
/// (`oxy-api-tenancy`) call beside [`OPENAI_API_URL`].
pub use configs::ANTHROPIC_API_URL;
