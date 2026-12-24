//! The LLM contract this domain speaks: `agentic_core::llm`, re-exported so
//! `crate::llm::*` imports keep working.
//!
//! The domain names no client: it asks the [`LlmClientFactory`] the
//! composition root hands it for a chat (`agentic_llm::ProviderClientFactory`
//! in production).

use std::sync::Arc;

pub use agentic_core::llm::*;

/// Builds a chat from a [`ClientSpec`]: a required value the composition root
/// passes in.
pub type AnalyticsChatFactory = Arc<dyn LlmClientFactory>;
