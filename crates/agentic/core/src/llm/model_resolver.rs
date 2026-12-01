//! [`ModelResolver`], one of the four pieces of `agentic_pipeline::platform::ProjectContext`.
//!
//! `ProjectContext` names types from four crates, so no single crate below the
//! facade can hold it. Since depth E6 it is made of four pieces, each in the
//! crate that owns its types: `ProjectConnectors` in `agentic-connector`,
//! `ModelResolver` in `agentic-core::llm` (in `agentic-llm` until domain R4), `MetricWorkspace` in `agentic-semantic`
//! and `ProjectHost` in `agentic-runtime`. A host implements the four pieces
//! (and `WorkspaceContext`'s three) and gets `ProjectContext` from the
//! facade's forwarding blanket impl, so it never depends on the facade. A test
//! fake implements `ProjectContext` directly instead, and then must not
//! implement the pieces. The defaults are `ProjectContext`'s, unchanged.

use async_trait::async_trait;

use super::ResolvedModelInfo;

/// The model a project's agent runs on, with its key.
#[async_trait]
pub trait ModelResolver: Send + Sync {
    async fn resolve_model(
        &self,
        model_ref: Option<&str>,
        has_explicit_model: bool,
    ) -> Option<ResolvedModelInfo>;
}
