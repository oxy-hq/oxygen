//! Port traits for what the pipeline needs from the host project.
//!
//! The traits are `agentic-ports`' since depth agentic-4 (A1) and are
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

pub use agentic_ports::platform::{
    CompileDispatcher, ConnectorProvider, MetricWorkspace, ModelResolver, MonitorScanPort,
    PlatformContext, ProjectConnectors, ProjectContext, ProjectHost, Requester, ResolvedConnectors,
    ResolvedPipelineDestination, SemanticWorkspace, ThreadOwnerLookup, ThreadScope, WorkspaceHost,
    build_llm_client, resolve_connectors,
};
