//! Port traits for what the pipeline needs from the host project.
//!
//! The traits are `agentic-runtime`'s (by way of `agentic-ports`, depth agentic-4) (A1) and are
//! re-exported here at their old paths; the adapters live in the host
//! (`oxy-workspace-runtime`). What stays here names a domain:
//!
//! - [`PlatformAsWorkspace`]: a [`PlatformContext`] as automation's
//!   [`agentic_automation::WorkspaceContext`], which is no longer its
//!   supertrait.
//! - [`preview`]: the automation-runner gate and the recovery loops' resolver
//!   call; [`preview_stamp`]: the preview stamp on a run.
//!
//! # Traits (re-exported)
//!
//! - [`ProjectContext`] — connector, model, secret resolution.
//! - [`ThreadOwnerLookup`] — thread ownership query (used by HTTP for auth).
//! - [`PlatformContext`] — [`ProjectContext`] plus the three workspace pieces.
//!   The full platform handle.

mod agent_connectors;
mod as_workspace;
pub mod preview;
pub mod preview_stamp;
#[cfg(test)]
mod project_forwarding_tests;

pub(crate) use agent_connectors::{fsm_connectors, react_connectors};
pub use as_workspace::{PlatformAsWorkspace, workspace_of};
pub use preview::{AirwayStepMode, IdentityResolver, PreviewScope, RunPlatformResolver};

pub(crate) use agentic_llm::build_llm_client;
pub(crate) use agentic_runtime::platform::resolve_connectors;
pub use agentic_runtime::platform::{
    CompileDispatcher, ConnectorProvider, PlatformContext, ProjectContext, Requester,
    ResolvedPipelineDestination, SemanticWorkspace, ThreadOwnerLookup, WorkspaceHost,
};
