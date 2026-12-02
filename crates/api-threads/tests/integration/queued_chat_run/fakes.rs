//! The bare platform and thread lookup `queued_chat_run` builds with: a
//! workspace with no requester, no connectors and no path on disk, and a
//! thread lookup that finds no thread. Copied from oxy-workspace-runtime's
//! `run_routes_workspace_scope` when `queued_chat_run` moved here with the
//! chat run's executor (depth E6 4/5): a test group cannot reach another
//! crate's.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agentic_pipeline::platform::{ProjectContext, ThreadOwnerLookup};
use async_trait::async_trait;
use uuid::Uuid;

/// The workspace the request is scoped to — what the workspace middleware
/// hands every agentic route. Nothing else on it is reachable from these routes.
/// It has no path on disk (`workspace_path()` is `None`), which is also what a
/// replica's context looks like.
pub(crate) struct Platform {
    pub(crate) workspace_id: Uuid,
}

#[async_trait]
impl ProjectContext for Platform {
    async fn resolve_connector(&self, _db: &str) -> Option<agentic_connector::ConnectorConfig> {
        None
    }
    async fn resolve_model(
        &self,
        _model_ref: Option<&str>,
        _explicit: bool,
    ) -> Option<agentic_core::llm::ResolvedModelInfo> {
        None
    }
    async fn resolve_secret(&self, _var: &str) -> Option<String> {
        None
    }
    fn workspace_id(&self) -> Uuid {
        self.workspace_id
    }
}

#[async_trait::async_trait]
impl agentic_pipeline::platform::ConnectorProvider for Platform {
    async fn get_connector(
        &self,
        name: &str,
    ) -> Result<Arc<dyn agentic_connector::DatabaseConnector>, String> {
        Err(format!("no connector {name}"))
    }
}

impl agentic_pipeline::platform::SemanticWorkspace for Platform {
    /// No rollup tier: a test host runs no rebuild worker.
    fn rollup_manifests(&self) -> Option<std::sync::Arc<dyn agentic_automation::RollupManifests>> {
        None
    }

    fn database_configs(&self) -> Vec<oxy_airlayer_compat::DatabaseConfig> {
        vec![]
    }
}

#[async_trait::async_trait]
impl agentic_pipeline::platform::WorkspaceHost for Platform {
    fn workspace_path(&self) -> Option<&Path> {
        None
    }
    async fn get_integration(
        &self,
        name: &str,
    ) -> Result<agentic_automation::workspace::IntegrationConfig, String> {
        Err(format!("no integration {name}"))
    }
    async fn list_automation_files(&self) -> Result<Vec<PathBuf>, String> {
        Ok(vec![])
    }
    async fn resolve_automation_yaml(
        &self,
        _r: &str,
    ) -> Result<String, agentic_pipeline::WorkspaceReadError> {
        Err("unused".into())
    }
}

/// Every run here is threadless, like scheduled and manual runs.
pub(crate) struct NoThreads;

#[async_trait]
impl ThreadOwnerLookup for NoThreads {
    async fn thread_owner(&self, _thread: Uuid) -> Result<Option<Option<Uuid>>, String> {
        Ok(None)
    }
}
