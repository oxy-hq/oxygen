//! The resolved project model a host hands the agentic domains.
//!
//! These lived in `agentic-analytics` (`config::ResolvedModelInfo`,
//! `config::yaml::LlmVendor`), then in `agentic-llm`; since domain R4 they are
//! part of the kernel's LLM contract, so the host that resolves a project's
//! model (`oxy-workspace-runtime`) names them without depending on a domain or
//! on the providers. `agentic-llm` and `agentic-analytics` re-export both at
//! their old paths.
//!
//! [`LlmVendor`] is part of the `.agentic.yml` JSON schema, but this crate
//! takes no `schemars`: `agentic-analytics` describes it with a mirror enum
//! (`config::yaml::vendor_schema`) that an exhaustive match keeps in step.

use std::collections::HashMap;

use serde::Deserialize;

/// LLM vendor / backend selector.
///
/// ```yaml
/// llm:
///   vendor: open_ai_compat   # Ollama, vLLM, LM Studio, LangDock, …
///   model: llama3.2
///   base_url: http://localhost:11434/v1
/// ```
///
/// `rename_all = "snake_case"` derives `open_ai` / `open_ai_compat` from the
/// variant names. The elided spellings (`openai`, `openai_compat`) are the ones
/// people actually reach for — and were what this doc comment advertised while
/// serde rejected them — so both are accepted as aliases.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LlmVendor {
    /// Anthropic Messages API (default).  Uses `ANTHROPIC_API_KEY`.
    #[default]
    Anthropic,
    /// OpenAI Responses API (`/v1/responses`).  Uses `OPENAI_API_KEY`.
    ///
    /// Note this is the **Responses** API, not Chat Completions — third-party
    /// OpenAI-compatible gateways that only implement `/chat/completions`
    /// (LangDock, many EU/self-hosted proxies) will 404 here. Use
    /// [`LlmVendor::OpenAiCompat`] for those.
    #[serde(alias = "openai")]
    OpenAi,
    /// OpenAI-compatible Chat Completions API (`/v1/chat/completions`).
    /// Suitable for Ollama, vLLM, LM Studio, LangDock, and similar
    /// self-hosted or third-party gateways.  Uses `OPENAI_API_KEY` as
    /// fallback (or pass `api_key` directly).
    #[serde(alias = "openai_compat")]
    OpenAiCompat,
}

/// Resolved model information from the project's `config.yml`.
///
/// Groups the model name, vendor, API key, and base URL that were scattered
/// across separate build-context fields.  Constructed by the host from
/// `ProjectManager::resolve_model()`.
#[derive(Debug, Clone)]
pub struct ResolvedModelInfo {
    /// Model name (e.g. `"claude-opus-4-6"`, `"gpt-4.1"`).
    pub model: String,
    /// LLM vendor resolved from the project model config.
    pub vendor: LlmVendor,
    /// Resolved API key from the model's `key_var` in `config.yml`.
    pub api_key: Option<String>,
    /// Base URL resolved from the project model config (e.g. Ollama's
    /// `api_url` or a custom OpenAI-compat endpoint).
    pub base_url: Option<String>,
    /// Azure deployment ID (e.g. `"my-gpt4o-deployment"`). Present only for
    /// Azure OpenAI models configured with `azure_deployment_id` in config.yml.
    pub azure_deployment_id: Option<String>,
    /// Azure API version (e.g. `"2025-03-01-preview"`). Present only for
    /// Azure OpenAI models configured with `azure_api_version` in config.yml.
    pub azure_api_version: Option<String>,
    /// Extra request headers from the model's `headers:` block, already
    /// resolved (a `{ env_var: … }` entry is looked up in the secret store by
    /// the host before it lands here). Needed by gateways that authenticate or
    /// route on a header rather than the bearer token.
    pub headers: Option<HashMap<String, String>>,
}
