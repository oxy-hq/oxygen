//! The four pieces of `agentic_pipeline::platform::ProjectContext` for
//! [`PreviewPlatformContext`] (depth E6). Every method is stated.

use std::sync::Arc;

use agentic_connector::{ConnectorConfig, DatabaseConnector, ProjectConnectors};
use agentic_core::llm::{ModelResolver, ResolvedModelInfo};
use agentic_runtime::airway_request::ResolvedPipelineDestination;
use agentic_runtime::compile_dispatch::CompileDispatcher;
use agentic_runtime::monitor_scan::MonitorScanPort;
use agentic_runtime::preview_scope::PreviewScope;
use agentic_runtime::project_host::ProjectHost;
use agentic_runtime::requester::Requester;
use async_trait::async_trait;
use oxy_airlayer_compat::query::{MetricWorkspace, SharedMetricSink};

use super::PreviewPlatformContext;

#[async_trait]
impl ProjectConnectors for PreviewPlatformContext {
    /// `None`: a bare config is built into an unwrapped connector by the
    /// caller. Everything reaches a database through
    /// [`Self::resolve_pre_built_connector`], which hands out a held one.
    async fn resolve_connector(&self, _db_name: &str) -> Option<ConnectorConfig> {
        None
    }

    async fn resolve_pre_built_connector(
        &self,
        db_name: &str,
    ) -> Option<Arc<dyn DatabaseConnector>> {
        match self.held_connector(db_name).await {
            Ok(conn) => Some(conn),
            Err(e) => {
                tracing::warn!(target: "preview", db = %db_name, "preview connector: {e}");
                None
            }
        }
    }

    /// `None`: react queries a preview through its held connectors
    /// ([`Self::resolve_pre_built_connector`]), never one built around them.
    /// A held Postgres, ClickHouse or read-only DuckDB connector already has
    /// a read-only path, and so does the managed Airhouse's preview connector
    /// (its `Scope::ReadOnly`, behind the run's verifier and overlay). The
    /// served chats' read-only Airhouse connector is no substitute: it reads
    /// production's tables directly, past the verifier and the overlay of the
    /// run's own writes, so an agent step would see different data from the
    /// steps around it.
    async fn read_only_connector(
        &self,
        _db_name: &str,
    ) -> Option<Arc<dyn agentic_connector::DatabaseConnector>> {
        None
    }
}

#[async_trait]
impl ModelResolver for PreviewPlatformContext {
    /// The branch's `config.yml` models, with the workspace's own LLM keys.
    async fn resolve_model(
        &self,
        model_ref: Option<&str>,
        has_explicit_model: bool,
    ) -> Option<ResolvedModelInfo> {
        self.pinned(self.inner.resolve_model(model_ref, has_explicit_model))
            .await
    }
}

impl MetricWorkspace for PreviewPlatformContext {
    /// Off, for the FSM and react alike: usage metrics would be attributed to
    /// the workspace production runs.
    fn metric_sink(&self) -> Option<SharedMetricSink> {
        None
    }

    fn metric_tree_runner(&self) -> Option<Arc<dyn oxy_airlayer_compat::MetricTreeRunner>> {
        None
    }

    /// Off: the runner builds its own connectors, outside the held ones.
    fn metric_tree_runner_system(&self) -> Option<Arc<dyn oxy_airlayer_compat::MetricTreeRunner>> {
        None
    }

    /// Off: the anomaly tools write anomaly rows.
    fn anomaly_store(&self) -> Option<Arc<dyn oxy_airlayer_compat::anomaly_store::AnomalyStore>> {
        None
    }
}

#[async_trait]
impl ProjectHost for PreviewPlatformContext {
    /// `None`, except on an Airway sample's platform: airway steps are held
    /// before a destination is resolved, and a destination is a write
    /// credential. A sample lands in the preview's own schemas on a Writer
    /// confined to them (`sample`, `airhouse_samples`).
    async fn resolve_pipeline_destination(
        &self,
        db_name: &str,
        dataset_name: &str,
    ) -> Option<ResolvedPipelineDestination> {
        self.sample_destination(db_name, dataset_name).await
    }

    /// The staging revision's row for the ref; a name scoped to another run
    /// is not this run's agent.
    async fn resolve_agent(
        &self,
        agent_id: &str,
    ) -> Result<Option<String>, agentic_runtime::workspace_host::WorkspaceReadError> {
        let name = self
            .own_name(agent_id)
            .map_err(agentic_runtime::workspace_host::WorkspaceReadError::Missing)?;
        self.pinned(self.inner.resolve_agent(name)).await
    }

    /// The staging revision's documents: `inner` is a manager at that
    /// revision, so this is the branch's markdown and never production's.
    async fn resolve_context_documents(
        &self,
        patterns: &[String],
    ) -> Result<Option<Vec<String>>, agentic_runtime::workspace_host::WorkspaceReadError> {
        self.pinned(self.inner.resolve_context_documents(patterns))
            .await
    }

    /// Never production's QuickBooks credentials, and on a rotate-on-use
    /// sample's platform nothing but its registered sandbox's
    /// (`sample_secrets`).
    async fn resolve_secret(&self, var_name: &str) -> Option<String> {
        if self.secret_withheld(var_name) {
            tracing::info!(target: "preview", var = %var_name,
                "a withheld credential does not resolve in a preview");
            return None;
        }
        ProjectHost::resolve_secret(&self.inner, var_name).await
    }

    /// Refused, except the rotated token of a sample's own sandbox grant,
    /// updated in place and never created (`sample_secrets`): the sampler is
    /// that grant's only rotator.
    async fn persist_secret(&self, var_name: &str, value: &str) -> Result<(), String> {
        self.persist_sandbox_token(var_name, value).await
    }

    fn workspace_id(&self) -> uuid::Uuid {
        self.workspace_id
    }

    /// Whoever the preview's request is for. A preview run is never queued
    /// (`queued_run`) and recovery retires one, so nothing drives it as this
    /// record — it only names who asked, as on every other run.
    fn requester(&self) -> Option<Requester> {
        self.inner.requester()
    }

    fn timezone(&self) -> Option<chrono_tz::Tz> {
        self.inner.timezone()
    }

    fn as_monitor_scan_port(&self) -> Option<&dyn MonitorScanPort> {
        None
    }

    fn compile_dispatcher(&self) -> Option<Arc<dyn CompileDispatcher>> {
        None
    }

    fn preview_scope(&self) -> Option<PreviewScope> {
        Some(self.scope.clone())
    }

    fn is_workspace_preview(&self) -> bool {
        true
    }

    /// A workspace preview is never a custom app's staging ask — only
    /// `OxyProjectContext` names an app here.
    fn staging_app_id(&self) -> Option<uuid::Uuid> {
        None
    }

    /// Nor is it a sandbox's.
    fn sandbox_environment(&self) -> Option<String> {
        None
    }

    /// The previewed org's `react_runtime` flag, read as a served chat reads
    /// it: a dry run's agent steps run on react, by default, wherever react
    /// can serve the agent. An org that cannot be read reads off.
    ///
    /// What react reaches here is what the FSM reaches: every connector comes
    /// from [`Self::resolve_pre_built_connector`], held. A held connector
    /// keeps its warehouse's own read-only path (`HoldingConnector::
    /// supports_read_only` forwards it), so Postgres and ClickHouse serve
    /// react behind the classifier, the read-only session and the
    /// warehouse's read-only query. The managed Airhouse's preview connector
    /// has its own read-only scope; an Airhouse that withholds the
    /// `read_only` claim fails react's readiness, and the agent stays on the
    /// FSM (`read_only_not_ready`).
    async fn react_runtime_enabled(&self) -> bool {
        crate::project_ctx::react_flag::react_runtime_for(
            self.inner.runtime_host().feature_flags(),
            self.flag_db.as_ref(),
            self.workspace_id,
        )
        .await
    }

    /// The previewed workspace's host's gate: a dry run's agent step spends
    /// the previewed org's model budget, so that org's kill switch stops it.
    fn llm_call_gate(&self) -> Arc<dyn agentic_core::llm::LlmCallGate> {
        self.inner.runtime_host().llm_call_gate()
    }

    /// `false`, whatever the org's `react_memory` flag says: a preview writes
    /// nothing, so a react run here reads and writes no notes and queues no
    /// merge.
    async fn react_memory_enabled(&self) -> bool {
        false
    }

    /// `None`: a preview's query results are not archived. The FSM keeps no
    /// copy of them either; a react run keeps its rows in the run's memory
    /// and the capped previews in its events, as on every host with no
    /// archive.
    fn result_archive(&self) -> Option<Arc<dyn agentic_runtime::react::ResultArchive>> {
        None
    }

    /// `None`: a preview runs the agent's configured model; the scripted
    /// engine seam is for tests only.
    fn react_engine(&self) -> Option<Box<dyn agentic_core::react::Engine>> {
        None
    }

    /// `None`: a preview is pinned to ITS revision on purpose. Re-resolving it
    /// to the workspace's promoted revision would run main's content under the
    /// preview's name.
    async fn rebuilt_at_current_revision(&self) -> Option<Arc<Self>> {
        None
    }
}
