//! The LLM contract (domain R4): the [`LlmProvider`] trait and the request and
//! response vocabulary it speaks, and the [`ModelResolver`] port with the
//! resolved project model it returns, so a domain names the contract rather than
//! the providers.
//!
//! The chat port (domain R7): [`LlmChat`], the tool loop and one-shot
//! completion a domain runs, built by a [`LlmClientFactory`] from a
//! [`ClientSpec`], with the data a client carries ([`GenAiContext`],
//! [`AdvisorConfig`]) and the provider-neutral helpers ([`retry`],
//! [`build_continue_messages`], [`inject_additional_properties_false`]).
//!
//! The call gate: [`LlmCallGate`], which a model call asks before it runs and
//! tells what it used (`call_gate`).
//!
//! The providers (Anthropic, OpenAI, OpenAI-compatible), the tool-loop client
//! and the engine stay in `agentic-llm`, which implements this trait and
//! re-exports everything here at its old paths (`agentic_llm::LlmProvider`,
//! `agentic_llm::LlmError`, …).

mod advisor_config;
mod call_gate;
mod chat;
mod error;
mod genai_context;
mod model_info;
mod model_resolver;
mod provider;
mod redact;
pub mod retry;
mod schema;
mod types;

pub use advisor_config::AdvisorConfig;
pub use call_gate::{
    LlmCallGate, LlmCallSource, LlmCallUsage, LlmCaller, LlmRecordError, LlmRefusal,
};
pub use chat::{
    ClientSpec, LlmChat, LlmClientFactory, ToolExecutor, ToolFuture, build_continue_messages,
};
pub use error::LlmError;
pub use genai_context::GenAiContext;
pub use model_info::{LlmVendor, ResolvedModelInfo};
pub use model_resolver::ModelResolver;
pub use provider::{LlmProvider, StreamRequest};
pub use redact::{OMITTED_ARGUMENTS, TraceRedaction};
pub use schema::inject_additional_properties_false;
pub use types::*;

/// The model a client calls when nothing names one. Moved here from
/// `agentic_llm` (domain R7), which re-exports it.
pub const DEFAULT_MODEL: &str = "claude-sonnet-5-5";
