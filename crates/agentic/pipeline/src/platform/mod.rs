//! Port traits for what the pipeline needs from the host project.
//!
//! Pipeline defines the contracts; adapters live in the host application
//! (`app::agentic_wiring`). This crate is platform-free — all `oxy::*`
//! imports are on the other side of these traits.
//!
//! # Traits
//!
//! - [`ProjectContext`] — connector, model, secret resolution.
//! - [`ThreadOwnerLookup`] — thread ownership query (used by HTTP for auth).
//! - [`PlatformContext`] — supertrait combining [`ProjectContext`] and
//!   [`agentic_automation::WorkspaceContext`]. The full platform handle.

mod agent_connectors;
pub mod preview;
pub mod preview_stamp;
#[cfg(test)]
mod project_forwarding_tests;

use std::sync::Arc;

pub(crate) use agent_connectors::{fsm_connectors, react_connectors};
pub use preview::{AirwayStepMode, IdentityResolver, PreviewScope, RunPlatformResolver};

use agentic_analytics::config::{LlmVendor, ResolvedModelInfo};
use agentic_analytics::{MetricTreeRunner, SharedMetricSink};
use agentic_automation::{WorkspaceContext, WorkspaceReadError};
use agentic_connector::{ConnectorConfig, DatabaseConnector, ProjectConnectors};
use agentic_llm::{
    AnthropicProvider, LlmClient, ModelResolver, OpenAiCompatProvider, OpenAiProvider,
};
use agentic_runtime::project_host::ProjectHost;
use agentic_semantic::MetricWorkspace;
use async_trait::async_trait;
use std::collections::HashMap;

/// Port for running a workspace anomaly scan for one granularity tier.
/// `agentic-runtime`'s since depth E6, re-exported here at its old path.
pub use agentic_runtime::monitor_scan::MonitorScanPort;

/// Host port for dispatching `TaskSpec::Compile`: `agentic-runtime`'s since
/// depth E3, re-exported here so its users keep their path. When a context
/// answers `None`, `TaskSpec::Compile` claims fail with a clear message.
pub use agentic_runtime::compile_dispatch::CompileDispatcher;

/// A `config.yml` database resolved into an airway destination.
/// `agentic-runtime`'s since depth E6 (beside `StartAirwayRequest`),
/// re-exported here at its old path.
pub use agentic_runtime::airway_request::ResolvedPipelineDestination;

/// Project config access — connectors, models, secrets.
///
/// Returns agentic-owned types. The adapter is responsible for translating
/// host-specific config into these shapes and for `tracing::warn!`-ing when
/// something is missing.
#[async_trait]
pub trait ProjectContext: Send + Sync {
    async fn resolve_connector(&self, db_name: &str) -> Option<ConnectorConfig>;

    /// Resolve a `config.yml` database name into an airway pipeline
    /// destination (kind + credentialed connection string). Handles
    /// secret substitution and per-subject `airhouse_managed` minting.
    /// Returns `None` when the database is unknown or its type has no
    /// airway destination mapping. Default `None` so adapters without
    /// airway support compile unchanged.
    /// `dataset_name` names which dataset is being landed. Most destinations
    /// ignore it — the connection alone identifies where writes go — but
    /// `postgres_managed` needs it to pick the pipeline's own writer role, so
    /// two pipelines landing into one org's database cannot use each other's
    /// credential.
    async fn resolve_pipeline_destination(
        &self,
        _db_name: &str,
        _dataset_name: &str,
    ) -> Option<ResolvedPipelineDestination> {
        None
    }

    /// Return a connector instance the host built itself, when the database
    /// type isn't representable as a [`ConnectorConfig`] variant in
    /// `agentic-connector`. Hosts use this for backends whose driver lives in
    /// a separate crate (e.g. `airhouse`). Default impl returns `None` so
    /// existing adapters compile unchanged; resolution falls through to
    /// [`Self::resolve_connector`].
    async fn resolve_pre_built_connector(
        &self,
        _db_name: &str,
    ) -> Option<Arc<dyn DatabaseConnector>> {
        None
    }

    async fn resolve_model(
        &self,
        model_ref: Option<&str>,
        has_explicit_model: bool,
    ) -> Option<ResolvedModelInfo>;

    /// The analytics agent `agent_ref` names, as YAML, from wherever the host
    /// serves the workspace. Same three-way shape as
    /// [`Self::resolve_context_documents`]:
    ///
    /// - `Ok(None)` — this host does not answer (the default: the CLI, test
    ///   fakes, a host with no compile boundary). The pipeline then reads the
    ///   working copy under the context root.
    /// - `Ok(Some(yaml))` — the definition.
    /// - `Err` — `Missing` when the host looked and has no such agent (the
    ///   caller's `404`), `Unavailable` when it could not look (retry, `503`),
    ///   `Invalid` when what it found is unusable. A host that answers is never
    ///   second-guessed by the disk.
    ///
    /// `agent_ref` is whatever the caller passed: a workspace-relative path
    /// (`agents/foo.agentic.yml`), the path without its extension, or a bare
    /// compile key. The host resolves it against what its compiler keyed.
    async fn resolve_agent(&self, _agent_ref: &str) -> Result<Option<String>, WorkspaceReadError> {
        Ok(None)
    }

    /// The `.md` documents an analytics agent's `context:` patterns reach,
    /// read from wherever the host serves the workspace: the compiled revision
    /// the agent's own definition came from, or the working copy on a node
    /// that is reading one.
    ///
    /// - `Ok(None)` — this host does not answer (the default: test fakes, a
    ///   host with no compile boundary). The solver then globs the context
    ///   root for them, as it did before this port existed.
    /// - `Ok(Some(documents))` — the answer, in the agent's pattern order. An
    ///   empty list is an answer too: this agent reads no documents.
    /// - `Err` — the host could not find out. `Unavailable` means come back;
    ///   it is what "not compiled yet" must arrive as. The run is not started
    ///   on an error: an agent quietly missing its documents answers anyway,
    ///   and nothing downstream can tell.
    ///
    /// `patterns` are the agent's `context:` entries verbatim. Which of them
    /// name markdown, and what they match, is the host's to decide in one
    /// place for the compiler and the reader alike.
    async fn resolve_context_documents(
        &self,
        _patterns: &[String],
    ) -> Result<Option<Vec<String>>, WorkspaceReadError> {
        Ok(None)
    }

    async fn resolve_secret(&self, var_name: &str) -> Option<String>;

    /// Persist (create or overwrite) a secret value under `var_name`.
    ///
    /// Used to write back a rotated OAuth refresh token (QuickBooks) so the
    /// next run starts from the freshest token. Defaults to an error so
    /// adapters and test fakes that don't support writes compile unchanged
    /// — the airway sink logs the failure rather than failing the run.
    async fn persist_secret(&self, _var_name: &str, _value: &str) -> Result<(), String> {
        Err("secret persistence is not supported by this context".into())
    }

    /// Workspace identifier stamped onto every run this context starts
    /// (`agentic_runs.workspace_id`). HTTP handlers + the scheduler tick
    /// pass this into `start_*_run` so out-of-process drivers (recovery
    /// loop, latency worker) can look the cached `PlatformContext` back
    /// up by id when they pick up a queued row.
    ///
    /// Defaults to the nil UUID so test fakes + the local single-workspace
    /// mode (where nil == `LOCAL_WORKSPACE_ID`) compile unchanged.
    fn workspace_id(&self) -> uuid::Uuid {
        uuid::Uuid::nil()
    }

    /// Who this context acts for, when a request built it: the authenticated
    /// user and the workspace role the request resolved. `None` for a context
    /// nothing requested — a driver tick, the CLI, a test fake — which is the
    /// default.
    ///
    /// Recorded on a run its request starts ([`Requester::KEY`]), so a driver
    /// in another process can rebuild the same identity rather than run the
    /// root on its own subject-less context.
    fn requester(&self) -> Option<Requester> {
        None
    }

    /// IANA timezone the host project resolves relative dates in, sourced
    /// from `config.yml` `timezone:`. Threaded into the solvers' "Today is …"
    /// date hint so "today"/"yesterday" match the operating timezone instead
    /// of UTC. Default `None` (UTC) so test fakes and non-Oxy adapters compile
    /// unchanged.
    fn timezone(&self) -> Option<chrono_tz::Tz> {
        None
    }

    /// Optional sink for Tier 1 analytics metric usage. Hosts with an
    /// observability backend return an adapter that writes into it;
    /// hosts without one (tests, embedded use) return `None` and
    /// metric recording is a silent no-op. Read by every served analytics
    /// run, on the FSM (`PipelineParams`) and on react
    /// (`react_served::observed`); never by a headless one.
    ///
    /// Default impl returns `None` so existing platform adapters keep
    /// compiling unchanged.
    fn metric_sink(&self) -> Option<SharedMetricSink> {
        None
    }

    /// Optional runner powering the analytics agent's metric-tree tools
    /// (`explain_metric`, `find_opportunities`, `metric_sensitivity`,
    /// `predict_impact`), on the FSM and on react. When `None` those tools
    /// are not exposed to the LLM. Hosts with a semantic model
    /// + connector pool return a runner that loads the layer and executes
    /// airlayer-compiled SQL through their connectors.
    fn metric_tree_runner(&self) -> Option<Arc<dyn MetricTreeRunner>> {
        None
    }

    /// System-mode metric-tree runner — same as [`Self::metric_tree_runner`]
    /// but doesn't gate on a per-request subject + role. Used by the cron
    /// scheduler (no user in scope) and other background paths. Hosts should
    /// return a runner that runs as an admin / service principal; tests and
    /// non-Oxy hosts can leave the default `None`.
    fn metric_tree_runner_system(&self) -> Option<Arc<dyn MetricTreeRunner>> {
        None
    }

    /// Optional anomaly store powering the `list_anomalies` / `detect_anomalies` /
    /// `explain_anomaly` tools: in the FSM's `RootCause` inquiry loop, and on
    /// react. Both runtimes offer them only with a [`Self::metric_tree_runner`]
    /// too, which their executor reads through. When `None` those tools are
    /// not exposed to the LLM. Default impl returns `None`.
    fn anomaly_store(&self) -> Option<Arc<dyn agentic_analytics::anomaly_store::AnomalyStore>> {
        None
    }

    /// Return a [`MonitorScanPort`] implementation if this context supports
    /// anomaly scanning. Default `None` so existing adapters compile unchanged.
    fn as_monitor_scan_port(&self) -> Option<&dyn MonitorScanPort> {
        None
    }

    /// Return a [`CompileDispatcher`] implementation if this context can
    /// drive `TaskSpec::Compile`. Default `None` so test fakes / adapters
    /// without the compile boundary compile unchanged.
    fn compile_dispatcher(&self) -> Option<Arc<dyn CompileDispatcher>> {
        None
    }

    /// The workspace preview this platform drives, if it is one. `None` — the
    /// default, and every production host's answer — means "not a preview".
    /// With `Some`, the executor holds work the preview platform cannot see
    /// into (an `airway` step) instead of running it. See [`preview`].
    fn preview_scope(&self) -> Option<PreviewScope> {
        None
    }

    /// Whether this platform serves a workspace preview of any kind: a staff
    /// dry run (it has a [`Self::preview_scope`]) or a request pinned to a
    /// preview, which reads a branch and writes nothing. `false` — every
    /// production host — means "not a preview". With `true` the pipeline builds
    /// no automation runner and runs no Airway
    /// step, whatever else the platform answers. See [`preview`].
    fn is_workspace_preview(&self) -> bool {
        self.preview_scope().is_some()
    }

    /// The custom app whose staging environment this platform holds writes
    /// for — a workspace preview that is a custom app's staging ask. `None`
    /// (the default) everywhere else. It only names the app in the run's
    /// stamp ([`preview_stamp`]); [`Self::is_workspace_preview`] decides.
    fn staging_app_id(&self) -> Option<uuid::Uuid> {
        None
    }

    /// The name of the sandbox (`dev-<handle>`) whose ask this platform holds
    /// writes for, when [`Self::staging_app_id`] names an app and the ask is
    /// not staging's. `None` for staging's own ask and everywhere else. It
    /// only scopes the run's stamp ([`preview_stamp`]) so a sandbox's run is
    /// never taken for staging's.
    fn sandbox_environment(&self) -> Option<String> {
        None
    }

    /// Whether the per-org `react_runtime` flag is on for this workspace's
    /// org. With it on, a served chat runs on the react runtime, whatever the
    /// agent's `runtime:` key says, and so does a staff dry run's agent step
    /// (the preview platform reads the previewed org's flag). `false`, the
    /// default and the answer of any host that cannot tell, keeps it on the
    /// FSM.
    async fn react_runtime_enabled(&self) -> bool {
        false
    }

    /// Whether the per-org `react_memory` flag is on for this workspace's
    /// org. With it on, a served react run reads and writes the requesting
    /// user's notes. `false`, the default and the answer of any host that
    /// cannot tell (a preview included), runs with no memory.
    async fn react_memory_enabled(&self) -> bool {
        false
    }

    /// A connector for `db_name` whose database refuses every write, for a
    /// react run, when the platform can build one where
    /// [`Self::resolve_pre_built_connector`] gives a connector with no
    /// read-only path: an `airhouse_managed` database, over a credential
    /// Airhouse confirmed read-only. A host holding writes (a preview-pinned
    /// request, a staging ask) hands it out held. `None`, the default and the
    /// answer of any host that cannot (a staff dry run), leaves the database
    /// as it is: react queries it through the host's own connector when that
    /// has a read-only path (a held Postgres or ClickHouse does), and keeps
    /// the agent on the FSM when it has none.
    async fn read_only_connector(&self, _db_name: &str) -> Option<Arc<dyn DatabaseConnector>> {
        None
    }

    /// Where a served react run stores its query results, so a table can page
    /// them later (`internal-docs/agent-engine-runtime.md`, "Results, tables
    /// and charts"). `None`, the default, stores nothing.
    fn result_archive(&self) -> Option<Arc<dyn agentic_runtime::react::ResultArchive>> {
        None
    }

    /// The engine a react run decides with in place of the agent's model.
    /// `None`, the default and every production host's answer, builds the
    /// agent's own `LlmEngine`. A test host returns a scripted engine here,
    /// since no model is reachable from a test; asked once per build, so a
    /// resumed run gets a fresh one.
    ///
    /// A test seam only: a production host must not override it. An engine
    /// returned here replaces the agent's model, key and thinking settings,
    /// so the run no longer answers on what the agent configured.
    #[doc(hidden)]
    fn react_engine(&self) -> Option<Box<dyn agentic_core::react::Engine>> {
        None
    }

    /// A context rebuilt at the workspace's CURRENT promoted revision, when
    /// that differs from the one this context is pinned to. `None` =
    /// unchanged, not pinned, or this host cannot rebuild.
    ///
    /// For a long-lived holder of a context — a driver that built one executor
    /// for a whole run — whose read just missed a ref the promoted revision
    /// may now serve. Without it a `NotInRevision` deferral re-asks the same
    /// pinned revision on every re-claim and can never succeed within the
    /// drive. A context returned here is pinned to the current revision, so
    /// asking it again answers `None`: a caller retries at most once.
    async fn at_current_promoted_revision(&self) -> Option<Arc<dyn PlatformContext>> {
        None
    }
}

/// The host path (depth E6): a type that implements the four pieces, and
/// [`WorkspaceContext`] (its three pieces, through automation's own blanket
/// impl), is a [`ProjectContext`]. Every method forwards explicitly, the
/// defaulted ones too, so a host's override in a piece is never shadowed by
/// this trait's default (`project_forwarding_tests`). The revision rebuild is
/// the one that converts: the piece hands back the host's own type, and only
/// here, where [`PlatformContext`] can be named, does it become the handle.
///
/// A test fake implements `ProjectContext` directly, as before, and then must
/// not implement the pieces.
#[async_trait]
impl<T> ProjectContext for T
where
    T: ProjectConnectors
        + ModelResolver
        + MetricWorkspace
        + ProjectHost
        + WorkspaceContext
        + 'static,
{
    async fn resolve_connector(&self, db_name: &str) -> Option<ConnectorConfig> {
        ProjectConnectors::resolve_connector(self, db_name).await
    }

    async fn resolve_pipeline_destination(
        &self,
        db_name: &str,
        dataset_name: &str,
    ) -> Option<ResolvedPipelineDestination> {
        ProjectHost::resolve_pipeline_destination(self, db_name, dataset_name).await
    }

    async fn resolve_pre_built_connector(
        &self,
        db_name: &str,
    ) -> Option<Arc<dyn DatabaseConnector>> {
        ProjectConnectors::resolve_pre_built_connector(self, db_name).await
    }

    async fn resolve_model(
        &self,
        model_ref: Option<&str>,
        has_explicit_model: bool,
    ) -> Option<ResolvedModelInfo> {
        ModelResolver::resolve_model(self, model_ref, has_explicit_model).await
    }

    async fn resolve_agent(&self, agent_ref: &str) -> Result<Option<String>, WorkspaceReadError> {
        ProjectHost::resolve_agent(self, agent_ref).await
    }

    async fn resolve_context_documents(
        &self,
        patterns: &[String],
    ) -> Result<Option<Vec<String>>, WorkspaceReadError> {
        ProjectHost::resolve_context_documents(self, patterns).await
    }

    async fn resolve_secret(&self, var_name: &str) -> Option<String> {
        ProjectHost::resolve_secret(self, var_name).await
    }

    async fn persist_secret(&self, var_name: &str, value: &str) -> Result<(), String> {
        ProjectHost::persist_secret(self, var_name, value).await
    }

    fn workspace_id(&self) -> uuid::Uuid {
        ProjectHost::workspace_id(self)
    }

    fn requester(&self) -> Option<Requester> {
        ProjectHost::requester(self)
    }

    fn timezone(&self) -> Option<chrono_tz::Tz> {
        ProjectHost::timezone(self)
    }

    fn metric_sink(&self) -> Option<SharedMetricSink> {
        MetricWorkspace::metric_sink(self)
    }

    fn metric_tree_runner(&self) -> Option<Arc<dyn MetricTreeRunner>> {
        MetricWorkspace::metric_tree_runner(self)
    }

    fn metric_tree_runner_system(&self) -> Option<Arc<dyn MetricTreeRunner>> {
        MetricWorkspace::metric_tree_runner_system(self)
    }

    fn anomaly_store(&self) -> Option<Arc<dyn agentic_analytics::anomaly_store::AnomalyStore>> {
        MetricWorkspace::anomaly_store(self)
    }

    fn as_monitor_scan_port(&self) -> Option<&dyn MonitorScanPort> {
        ProjectHost::as_monitor_scan_port(self)
    }

    fn compile_dispatcher(&self) -> Option<Arc<dyn CompileDispatcher>> {
        ProjectHost::compile_dispatcher(self)
    }

    fn preview_scope(&self) -> Option<PreviewScope> {
        ProjectHost::preview_scope(self)
    }

    fn is_workspace_preview(&self) -> bool {
        ProjectHost::is_workspace_preview(self)
    }

    fn staging_app_id(&self) -> Option<uuid::Uuid> {
        ProjectHost::staging_app_id(self)
    }

    fn sandbox_environment(&self) -> Option<String> {
        ProjectHost::sandbox_environment(self)
    }

    async fn react_runtime_enabled(&self) -> bool {
        ProjectHost::react_runtime_enabled(self).await
    }

    async fn react_memory_enabled(&self) -> bool {
        ProjectHost::react_memory_enabled(self).await
    }

    async fn read_only_connector(&self, db_name: &str) -> Option<Arc<dyn DatabaseConnector>> {
        ProjectConnectors::read_only_connector(self, db_name).await
    }

    fn result_archive(&self) -> Option<Arc<dyn agentic_runtime::react::ResultArchive>> {
        ProjectHost::result_archive(self)
    }

    #[doc(hidden)]
    fn react_engine(&self) -> Option<Box<dyn agentic_core::react::Engine>> {
        ProjectHost::react_engine(self)
    }

    async fn at_current_promoted_revision(&self) -> Option<Arc<dyn PlatformContext>> {
        let fresh: Arc<T> = ProjectHost::rebuilt_at_current_revision(self).await?;
        Some(fresh)
    }
}

// `ThreadScope` and `ThreadOwnerLookup` live in agentic-runtime beside
// `AgenticState`, which holds the lookup (`internal-docs/crate-tiers.md`,
// stage B); re-exported here at their old path.
pub use agentic_runtime::agentic_state::{ThreadOwnerLookup, ThreadScope};

/// The person a run was started for. `agentic-runtime`'s since depth E6
/// (run-metadata vocabulary), re-exported here at its old path.
pub use agentic_runtime::requester::Requester;

/// Combined platform handle.
///
/// Pipeline uses this anywhere it needs both project config *and* automation
/// workspace operations from the same object. The host provides a single
/// concrete type (e.g. `app::agentic_wiring::OxyProjectContext`) that
/// implements both of the component traits; the blanket impl below lifts
/// that into [`PlatformContext`] automatically.
pub trait PlatformContext: ProjectContext + WorkspaceContext {}

impl<T> PlatformContext for T where T: ProjectContext + WorkspaceContext + ?Sized {}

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
