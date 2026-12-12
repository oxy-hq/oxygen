//! `CompiledDefinitions` for `ConfigManager<S>` itself (domain S7-3b(ii)):
//! the manager holds the compiled-vs-disk choice these reads make, so a helper
//! that takes `&dyn CompiledDefinitions` can be handed the bare config manager
//! (the experiment and eval surfaces' tests do) as well as a
//! `WorkspaceManager`, whose impl delegates to the same inherent methods.
//! Each method calls the inherent one of the same name, by path, so the trait
//! method cannot recurse into itself.

use async_trait::async_trait;
use oxy_config::artifacts::{
    AgentEntry, AgentRef, ArtifactError, AutomationEntry, CompiledArtifact, ContextDocuments,
    EvalTest, EvalTests, PipelineEntry, SimulationEntry,
};
use oxy_config::revision_reads::{
    ContextGraphSources, RevisionFile, RevisionFileEntry, ServedRevision,
};
use oxy_config::workspace_source::CompiledDefinitions;

use crate::config::{ConfigManager, DiskSlot};

#[async_trait]
impl<S: DiskSlot + Send + Sync> CompiledDefinitions for ConfigManager<S> {
    async fn automation_definition(
        &self,
        file_path: &str,
    ) -> Result<Option<serde_json::Value>, ArtifactError> {
        ConfigManager::automation_definition(self, file_path).await
    }

    async fn pipeline_definition(
        &self,
        file_path: &str,
    ) -> Result<Option<serde_json::Value>, ArtifactError> {
        ConfigManager::pipeline_definition(self, file_path).await
    }

    async fn verified_query_content(
        &self,
        file_path: &str,
    ) -> Result<Option<String>, ArtifactError> {
        ConfigManager::verified_query_content(self, file_path).await
    }

    async fn agent_by_ref(&self, agent_ref: &str) -> Result<Option<AgentRef>, ArtifactError> {
        ConfigManager::agent_by_ref(self, agent_ref).await
    }

    async fn monitor_config(&self) -> Result<Option<serde_json::Value>, ArtifactError> {
        ConfigManager::monitor_config(self).await
    }

    async fn reconcile_config(&self) -> Result<Option<serde_json::Value>, ArtifactError> {
        ConfigManager::reconcile_config(self).await
    }

    async fn world_model_config(&self) -> Result<Option<serde_json::Value>, ArtifactError> {
        ConfigManager::world_model_config(self).await
    }

    async fn context_documents(
        &self,
        patterns: &[String],
    ) -> Result<ContextDocuments, ArtifactError> {
        ConfigManager::context_documents(self, patterns).await
    }

    async fn list_automations(&self) -> Result<Vec<AutomationEntry>, ArtifactError> {
        ConfigManager::list_automations(self).await
    }

    async fn eval_test(&self, file_path: &str) -> Result<EvalTest, ArtifactError> {
        ConfigManager::eval_test(self, file_path).await
    }

    async fn list_analytics_agents(&self) -> Result<Vec<AgentEntry>, ArtifactError> {
        ConfigManager::list_analytics_agents(self).await
    }

    async fn list_pipelines(&self) -> Result<Vec<PipelineEntry>, ArtifactError> {
        ConfigManager::list_pipelines(self).await
    }

    async fn list_simulations(&self) -> Result<Vec<SimulationEntry>, ArtifactError> {
        ConfigManager::list_simulations(self).await
    }

    async fn simulation_definition(
        &self,
        name: &str,
    ) -> Result<Option<serde_json::Value>, ArtifactError> {
        ConfigManager::simulation_definition(self, name).await
    }

    async fn list_eval_tests(&self) -> Result<EvalTests, ArtifactError> {
        ConfigManager::list_eval_tests(self).await
    }

    async fn promoted_semantic_entities(
        &self,
    ) -> Result<(Vec<CompiledArtifact>, Vec<CompiledArtifact>), ArtifactError> {
        ConfigManager::promoted_semantic_entities(self).await
    }

    async fn served_revision(&self) -> Result<ServedRevision, ArtifactError> {
        ConfigManager::served_revision(self).await
    }

    async fn revision_files(&self) -> Result<Vec<RevisionFileEntry>, ArtifactError> {
        ConfigManager::revision_files(self).await
    }

    async fn revision_file(&self, path: &str) -> Result<Option<RevisionFile>, ArtifactError> {
        ConfigManager::revision_file(self, path).await
    }

    async fn context_graph_sources(&self) -> Result<ContextGraphSources, ArtifactError> {
        ConfigManager::context_graph_sources(self).await
    }
}
