//! The platform handle: what a run needs from the host project and workspace.
//!
//! The adapters live in the host (`oxy-workspace-runtime` implements the
//! pieces); this crate is platform-free.
//!
//! - [`ProjectContext`]: connector, model, secret resolution, flags.
//! - [`PlatformContext`]: [`ProjectContext`] plus the three workspace pieces
//!   ([`ConnectorProvider`], [`SemanticWorkspace`], [`WorkspaceHost`]). The
//!   full platform handle. It names no domain crate: automation's
//!   `WorkspaceContext` is not a supertrait, and `agentic-pipeline`'s
//!   `PlatformAsWorkspace` gives a handle that view when automation needs it.
//! - [`RunPlatformResolver`]: which platform a root run is driven with.
//!
//! Out of `agentic_pipeline::platform` (depth agentic-4, A1), then out of
//! `agentic-ports` into this crate when that one dissolved (domain R5); pipeline
//! re-exports every item here at its old path.

mod project_context;
mod resolver;

use std::collections::HashMap;
use std::sync::Arc;

use agentic_core::connector::{ConnectorConfig, DatabaseConnector};

pub use project_context::ProjectContext;
pub use resolver::{IdentityResolver, RunPlatformResolver};

pub use crate::project_host::ProjectHost;
pub use crate::workspace_host::WorkspaceHost;
/// The pieces the platform handle is made of, from the crates that own their
/// types (the kernel, this crate, `oxy-airlayer-compat`): the four of [`ProjectContext`] and the three workspace ones of
/// [`PlatformContext`]. Re-exported so a host or a test fake can name them
/// where it names the handle.
pub use agentic_core::connector::{ConnectorProvider, ProjectConnectors};
pub use agentic_core::llm::ModelResolver;
/// The semantic pieces: `oxy-airlayer-compat`'s since domain R5 (out of
/// `agentic-semantic`, which re-exports them), so this crate can name them.
pub use oxy_airlayer_compat::workspace_semantic::{MetricWorkspace, SemanticWorkspace};

/// Port for running a workspace anomaly scan for one granularity tier.
/// `agentic-runtime`'s since depth E6.
pub use crate::monitor_scan::MonitorScanPort;

/// Host port for dispatching `TaskSpec::Compile`: `agentic-runtime`'s since
/// depth E3. When a context answers `None`, `TaskSpec::Compile` claims fail
/// with a clear message.
pub use crate::compile_dispatch::CompileDispatcher;

/// A `config.yml` database resolved into an airway destination.
/// `agentic-runtime`'s since depth E6 (beside `StartAirwayRequest`).
pub use crate::airway_request::ResolvedPipelineDestination;

/// What an automation's `airway` step does inside a preview run, and the
/// preview a platform is driving: `agentic-runtime`'s since depth E6.
pub use crate::preview_scope::{AirwayStepMode, PreviewScope};

// `ThreadScope` and `ThreadOwnerLookup` live in agentic-runtime beside
// `AgenticState`, which holds the lookup (`internal-docs/crate-tiers.md`,
// stage B).
pub use crate::agentic_state::{ThreadOwnerLookup, ThreadScope};

/// The person a run was started for. `agentic-runtime`'s since depth E6
/// (run-metadata vocabulary).
pub use crate::requester::Requester;

/// Combined platform handle.
///
/// Anything that needs both project config *and* the workspace from the same
/// object takes this. The host provides a single concrete type (e.g.
/// `oxy_workspace_runtime::OxyProjectContext`) that implements the seven
/// pieces; the blanket impls lift that into [`ProjectContext`] and then
/// [`PlatformContext`]. A test fake implements [`ProjectContext`] directly and
/// the three workspace pieces.
///
/// Automation's `WorkspaceContext` is no longer a supertrait (depth
/// agentic-4, A1): it is exactly the three workspace pieces, through
/// automation's own blanket impl, so a handle reaches it through
/// `agentic_pipeline::platform::PlatformAsWorkspace`, which forwards them.
pub trait PlatformContext:
    ProjectContext + ConnectorProvider + SemanticWorkspace + WorkspaceHost
{
}

impl<T> PlatformContext for T where
    T: ProjectContext + ConnectorProvider + SemanticWorkspace + WorkspaceHost + ?Sized
{
}

/// Result of resolving a batch of database names: configs that
/// `agentic-connector` knows how to dispatch, plus host-built connector
/// instances for backends whose drivers live outside `agentic-connector`.
pub struct ResolvedConnectors {
    pub configs: Vec<(String, ConnectorConfig)>,
    pub pre_built: HashMap<String, Arc<dyn DatabaseConnector>>,
}

/// Resolve a batch of database names. For each name, the host's pre-built
/// path is checked first (so a host can override the dispatch), then the
/// config path. Names that resolve to neither are silently skipped.
///
/// The names resolve at once (a pre-built connector can be a round trip to
/// the host); the answers are taken in `db_names` order, so `configs` keeps
/// that order, as before.
pub async fn resolve_connectors(
    db_names: &[String],
    ctx: &dyn ProjectContext,
) -> ResolvedConnectors {
    let answers = futures::future::join_all(db_names.iter().map(|name| resolve_one(name, ctx)));
    let mut configs = Vec::new();
    let mut pre_built = HashMap::new();
    for (name, answer) in db_names.iter().zip(answers.await) {
        match answer {
            Some(Resolved::PreBuilt(conn)) => {
                pre_built.insert(name.clone(), conn);
            }
            Some(Resolved::Config(cfg)) => configs.push((name.clone(), cfg)),
            None => {}
        }
    }
    ResolvedConnectors { configs, pre_built }
}

/// What one name resolved to, for [`resolve_connectors`].
enum Resolved {
    PreBuilt(Arc<dyn DatabaseConnector>),
    Config(ConnectorConfig),
}

/// The host's pre-built connector for `name`, else its config.
async fn resolve_one(name: &str, ctx: &dyn ProjectContext) -> Option<Resolved> {
    match ctx.resolve_pre_built_connector(name).await {
        Some(conn) => Some(Resolved::PreBuilt(conn)),
        None => ctx.resolve_connector(name).await.map(Resolved::Config),
    }
}
