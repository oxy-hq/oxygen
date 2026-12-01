//! The LLM contract (domain R4): the [`LlmProvider`] trait and the request and
//! response vocabulary it speaks, and the [`ModelResolver`] port with the
//! resolved project model it returns, so a domain names the contract rather than
//! the providers.
//!
//! The providers (Anthropic, OpenAI, OpenAI-compatible), the tool-loop client
//! and the engine stay in `agentic-llm`, which implements this trait and
//! re-exports everything here at its old paths (`agentic_llm::LlmProvider`,
//! `agentic_llm::LlmError`, …).

mod error;
mod model_info;
mod model_resolver;
mod provider;
mod types;

pub use error::LlmError;
pub use model_info::{LlmVendor, ResolvedModelInfo};
pub use model_resolver::ModelResolver;
pub use provider::{LlmProvider, StreamRequest};
pub use types::*;
