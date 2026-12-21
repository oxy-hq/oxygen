//! LLM provider abstraction: Anthropic and OpenAI with token-level streaming.
//!
//! # Streaming
//!
//! [`LlmProvider::stream`] returns a [`Stream`](futures_core::Stream) of [`Chunk`] items.
//! [`LlmClient::run_with_tools`] consumes the stream and emits granular
//! [`CoreEvent`](agentic_core::CoreEvent)s:
//! [`LlmStart`](agentic_core::CoreEvent::LlmStart),
//! [`LlmToken`](agentic_core::CoreEvent::LlmToken),
//! [`LlmEnd`](agentic_core::CoreEvent::LlmEnd),
//! [`ThinkingStart`](agentic_core::CoreEvent::ThinkingStart),
//! [`ThinkingToken`](agentic_core::CoreEvent::ThinkingToken),
//! [`ThinkingEnd`](agentic_core::CoreEvent::ThinkingEnd).
//!
//! # Thinking support
//!
//! Both Anthropic and OpenAI use encrypted opaque blobs for reasoning
//! continuity.  These blobs **must** be passed back verbatim during tool-use
//! loops within a single FSM state via [`ContentBlock::Thinking`] /
//! [`ContentBlock::RedactedThinking`].  They **never** cross FSM state
//! boundaries — the orchestrator discards [`LlmOutput::raw_content_blocks`]
//! on every state transition.

mod constants;
pub use constants::DEFAULT_MODEL;

pub mod genai;
pub mod pricing;
// `retry` moved to `agentic_core::llm::retry` (domain R7); the glob below
// re-exports it at `agentic_llm::retry`.
pub use genai::{GenAiContext, TraceRedaction};

// The contract (provider trait, request/response vocabulary, error, the
// `ModelResolver` port and `ResolvedModelInfo`/`LlmVendor`) lives in
// `agentic_core::llm` since domain R4; re-exported here at its old paths.
pub use agentic_core::llm::*;

mod documents;
pub use documents::{
    Attachment, AttachmentError, AttachmentKind, DocumentLimits, PDF_MIME, PDF_SIGNATURE, PdfInput,
};

mod images;
pub use images::{
    ImageCompletionError, ImageInput, ImageLimits, ImageMediaType, ImageRequest, ImageWire,
    ManyImages, Patches,
};

mod sse;

mod advisor;
pub use advisor::AdvisorConfig;

mod anthropic;

mod strict_schema;
pub use anthropic::AnthropicProvider;

mod openai;
pub use openai::OpenAiProvider;
pub use openai::inject_additional_properties_false;
pub use openai::validate_openai_strict_schema;

mod openai_compat;
pub use openai_compat::OpenAiCompatProvider;

mod client;
pub use client::{LlmClient, TurnAnswer, TurnRequest};

mod model_client;
pub use model_client::build_llm_client;

// The adapters for the kernel chat port (domain R7).
mod chat;
pub use chat::{ProviderClientFactory, client_for_spec};

/// A workspace's model for one completion (domain R5, from `agentic-ports`).
pub mod one_shot;

pub mod engine;
pub use engine::LlmEngine;

mod evaluator;
pub use evaluator::LlmConsistencyEvaluator;

#[cfg(test)]
mod advisor_stream_tests;
#[cfg(test)]
mod tests;
