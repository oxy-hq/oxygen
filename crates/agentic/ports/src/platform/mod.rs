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
//! Out of `agentic_pipeline::platform` (depth agentic-4, A1); pipeline
//! re-exports every item here at its old path.

mod project_context;
mod resolver;

use std::collections::HashMap;
use std::sync::Arc;

use agentic_connector::{ConnectorConfig, DatabaseConnector};
use agentic_llm::{
    AnthropicProvider, LlmClient, LlmVendor, OpenAiCompatProvider, OpenAiProvider,
    ResolvedModelInfo,
};

pub use project_context::ProjectContext;
pub use resolver::{IdentityResolver, RunPlatformResolver};

/// The pieces the platform handle is made of, from the tier-1 crates that own
/// their types: the four of [`ProjectContext`] and the three workspace ones of
/// [`PlatformContext`]. Re-exported so a host or a test fake can name them
/// where it names the handle.
pub use agentic_connector::{ConnectorProvider, ProjectConnectors};
pub use agentic_llm::ModelResolver;
pub use agentic_runtime::project_host::ProjectHost;
pub use agentic_runtime::workspace_host::WorkspaceHost;
pub use agentic_semantic::{MetricWorkspace, SemanticWorkspace};

/// Port for running a workspace anomaly scan for one granularity tier.
/// `agentic-runtime`'s since depth E6.
pub use agentic_runtime::monitor_scan::MonitorScanPort;

/// Host port for dispatching `TaskSpec::Compile`: `agentic-runtime`'s since
/// depth E3. When a context answers `None`, `TaskSpec::Compile` claims fail
/// with a clear message.
pub use agentic_runtime::compile_dispatch::CompileDispatcher;

/// A `config.yml` database resolved into an airway destination.
/// `agentic-runtime`'s since depth E6 (beside `StartAirwayRequest`).
pub use agentic_runtime::airway_request::ResolvedPipelineDestination;

/// What an automation's `airway` step does inside a preview run, and the
/// preview a platform is driving: `agentic-runtime`'s since depth E6.
pub use agentic_runtime::preview_scope::{AirwayStepMode, PreviewScope};

// `ThreadScope` and `ThreadOwnerLookup` live in agentic-runtime beside
// `AgenticState`, which holds the lookup (`internal-docs/crate-tiers.md`,
// stage B).
pub use agentic_runtime::agentic_state::{ThreadOwnerLookup, ThreadScope};

/// The person a run was started for. `agentic-runtime`'s since depth E6
/// (run-metadata vocabulary).
pub use agentic_runtime::requester::Requester;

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
pub async fn resolve_connectors(
    db_names: &[String],
    ctx: &dyn ProjectContext,
) -> ResolvedConnectors {
    let mut configs = Vec::new();
    let mut pre_built = HashMap::new();
    for name in db_names {
        if let Some(conn) = ctx.resolve_pre_built_connector(name).await {
            pre_built.insert(name.clone(), conn);
        } else if let Some(cfg) = ctx.resolve_connector(name).await {
            configs.push((name.clone(), cfg));
        }
    }
    ResolvedConnectors { configs, pre_built }
}

/// Build an [`LlmClient`] from a [`ResolvedModelInfo`], dispatching on vendor.
///
/// Azure OpenAI models are detected via `azure_deployment_id` / `azure_api_version`
/// and routed to [`OpenAiCompatProvider`] (Chat Completions) with the correct
/// deployment URL, bypassing the Responses API used by [`OpenAiProvider`].
pub fn build_llm_client(info: &ResolvedModelInfo) -> LlmClient {
    let api_key = info.api_key.as_deref().unwrap_or("");
    let extra_headers = || info.headers.clone().unwrap_or_default();
    if let (Some(deployment_id), Some(api_version), Some(base_url)) = (
        info.azure_deployment_id.as_deref(),
        info.azure_api_version.as_deref(),
        info.base_url.as_deref(),
    ) {
        return LlmClient::with_provider(
            OpenAiCompatProvider::for_azure(
                api_key,
                &info.model,
                base_url,
                deployment_id,
                api_version,
            )
            .with_headers(extra_headers()),
        );
    }
    if info.azure_deployment_id.is_some()
        && info.azure_api_version.is_some()
        && info.base_url.is_none()
    {
        tracing::warn!(
            "Azure config has deployment_id and api_version set but no base_url; \
             falling back to standard OpenAI."
        );
    } else if info.azure_deployment_id.is_some() != info.azure_api_version.is_some() {
        tracing::warn!(
            "Azure config is incomplete: both azure_deployment_id and azure_api_version must \
             be set together. Falling back to standard OpenAI."
        );
    }
    // `base_url` and `headers` are honored on every branch. Dropping `base_url`
    // on the Anthropic arm would silently route a `vendor: anthropic` model with
    // a custom `api_url` to api.anthropic.com (leaking the key), and dropping
    // `headers` 401s a judge/agent behind a header-auth gateway (Portkey/Helicone).
    // Kept in lockstep with `agentic_analytics::config::build_llm_client`.
    match &info.vendor {
        LlmVendor::Anthropic => {
            let provider = match info.base_url.as_deref() {
                Some(url) => AnthropicProvider::with_base_url(api_key, &info.model, url),
                None => AnthropicProvider::new(api_key, &info.model),
            };
            LlmClient::with_provider(provider.with_headers(extra_headers()))
        }
        LlmVendor::OpenAi => {
            let provider = match info.base_url.as_deref() {
                Some(url) => OpenAiProvider::with_base_url(api_key, &info.model, url),
                None => OpenAiProvider::new(api_key, &info.model),
            };
            LlmClient::with_provider(provider.with_headers(extra_headers()))
        }
        LlmVendor::OpenAiCompat => {
            let url = info
                .base_url
                .as_deref()
                .unwrap_or("http://localhost:11434/v1");
            LlmClient::with_provider(
                OpenAiCompatProvider::new(api_key, &info.model, url).with_headers(extra_headers()),
            )
        }
    }
}
