//! `oxy`'s implementations of the workspace ports in
//! `oxy_config::workspace_source` (depth G4a, wave G): every trait there, for
//! `WorkspaceManager<S>`, each method delegating to the `ConfigManager`,
//! `config::scan` or `SecretsManager` call of the same name. The bounds are
//! the ones those calls already carry, so a port exposes no more than the
//! manager does: the generic `impl<S: DiskSlot>` reads for both capabilities,
//! `ResolveWorkspaceFile` per capability, and the `ConfigManager<WorkingCopy>`
//! reads only through `WorkingCopySource`.
//!
//! A read-only manager is not a working-copy source; this does not compile:
//!
//! ```compile_fail
//! fn needs<T: oxy_config::workspace_source::WorkingCopySource>() {}
//! needs::<oxy::adapters::workspace::manager::WorkspaceManager<oxy::config::ReadOnly>>();
//! ```

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use oxy_config::artifacts::{
    AgentEntry, AgentRef, ArtifactError, AutomationEntry, CompiledArtifact, ContextDocuments,
    EvalTest, EvalTests, PipelineEntry, SimulationEntry,
};
use oxy_config::model::Config;
use oxy_config::revision_reads::{
    ContextGraphSources, RevisionFile, RevisionFileEntry, ServedRevision,
};
use oxy_config::scan_dir::{
    MaterialisedContext, MaterialisedMonitorConfig, ScanDir, SemanticEntity, SemanticTarget,
};
use oxy_config::test_config::TestFileConfig;
use oxy_config::workspace_origin::Origin;
use oxy_config::workspace_source::{
    CompiledDefinitions, DiskProbe, IfStoreUnavailable, OpenConfig, OpenReadOnly, OpenSecrets,
    OpenWorkspace, OpenWorkspaceById, OpenWorkspaceByIdError, OpenWorkspaceError, OpenedWorkspace,
    ReadOnlyWorkspaceOpener, WorkingCopyPath, WorkingCopyPathError, WorkingCopySource,
    WorkspaceConfig, WorkspaceIdentity, WorkspaceOpener, WorkspaceScan, WorkspaceSecretWrites,
    WorkspaceSecrets, WorkspaceSource,
};
use oxy_shared::errors::OxyError;
use oxy_shared::secret_resolver::{SecretResolver, SecretWriter};
use uuid::Uuid;

use super::builder::WorkspaceBuilder;
use super::manager::WorkspaceManager;
use crate::config::{DiskSlot, WorkingCopy, scan};
use oxy_platform::secrets::secret_manager::SecretManagerService;
use oxy_platform::secrets::store::SecretsManager;

impl<S: Send + Sync> WorkspaceIdentity for WorkspaceManager<S> {
    fn workspace_id(&self) -> Uuid {
        self.workspace_id
    }

    fn revision_id(&self) -> Option<Uuid> {
        self.config_manager.revision_id()
    }

    fn origin(&self) -> Origin {
        self.config_manager.origin()
    }
}

impl<S: Send + Sync> WorkspaceConfig for WorkspaceManager<S> {
    fn config(&self) -> &Config {
        self.config_manager.get_config()
    }
}

#[async_trait]
impl<S: DiskSlot + Send + Sync> CompiledDefinitions for WorkspaceManager<S> {
    async fn automation_definition(
        &self,
        file_path: &str,
    ) -> Result<Option<serde_json::Value>, ArtifactError> {
        self.config_manager.automation_definition(file_path).await
    }

    async fn pipeline_definition(
        &self,
        file_path: &str,
    ) -> Result<Option<serde_json::Value>, ArtifactError> {
        self.config_manager.pipeline_definition(file_path).await
    }

    async fn verified_query_content(
        &self,
        file_path: &str,
    ) -> Result<Option<String>, ArtifactError> {
        self.config_manager.verified_query_content(file_path).await
    }

    async fn agent_by_ref(&self, agent_ref: &str) -> Result<Option<AgentRef>, ArtifactError> {
        self.config_manager.agent_by_ref(agent_ref).await
    }

    async fn monitor_config(&self) -> Result<Option<serde_json::Value>, ArtifactError> {
        self.config_manager.monitor_config().await
    }

    async fn reconcile_config(&self) -> Result<Option<serde_json::Value>, ArtifactError> {
        self.config_manager.reconcile_config().await
    }

    async fn world_model_config(&self) -> Result<Option<serde_json::Value>, ArtifactError> {
        self.config_manager.world_model_config().await
    }

    async fn context_documents(
        &self,
        patterns: &[String],
    ) -> Result<ContextDocuments, ArtifactError> {
        self.config_manager.context_documents(patterns).await
    }

    async fn list_automations(&self) -> Result<Vec<AutomationEntry>, ArtifactError> {
        self.config_manager.list_automations().await
    }

    async fn eval_test(&self, file_path: &str) -> Result<EvalTest, ArtifactError> {
        self.config_manager.eval_test(file_path).await
    }

    async fn list_analytics_agents(&self) -> Result<Vec<AgentEntry>, ArtifactError> {
        self.config_manager.list_analytics_agents().await
    }

    async fn list_pipelines(&self) -> Result<Vec<PipelineEntry>, ArtifactError> {
        self.config_manager.list_pipelines().await
    }

    async fn list_simulations(&self) -> Result<Vec<SimulationEntry>, ArtifactError> {
        self.config_manager.list_simulations().await
    }

    async fn simulation_definition(
        &self,
        name: &str,
    ) -> Result<Option<serde_json::Value>, ArtifactError> {
        self.config_manager.simulation_definition(name).await
    }

    async fn list_eval_tests(&self) -> Result<EvalTests, ArtifactError> {
        self.config_manager.list_eval_tests().await
    }

    async fn promoted_semantic_entities(
        &self,
    ) -> Result<(Vec<CompiledArtifact>, Vec<CompiledArtifact>), ArtifactError> {
        self.config_manager.promoted_semantic_entities().await
    }

    async fn served_revision(&self) -> Result<ServedRevision, ArtifactError> {
        self.config_manager.served_revision().await
    }

    async fn revision_files(&self) -> Result<Vec<RevisionFileEntry>, ArtifactError> {
        self.config_manager.revision_files().await
    }

    async fn revision_file(&self, path: &str) -> Result<Option<RevisionFile>, ArtifactError> {
        self.config_manager.revision_file(path).await
    }

    async fn context_graph_sources(&self) -> Result<ContextGraphSources, ArtifactError> {
        self.config_manager.context_graph_sources().await
    }
}

#[async_trait]
impl<S: DiskSlot + Send + Sync> WorkspaceScan for WorkspaceManager<S> {
    async fn scan_dir(&self) -> Result<ScanDir, ArtifactError> {
        scan::scan_dir(&self.config_manager).await
    }

    async fn compiled_scan_dir(&self) -> Result<ScanDir, ArtifactError> {
        scan::compiled_scan_dir(&self.config_manager).await
    }

    async fn materialise_agent_context(
        &self,
    ) -> Result<Option<MaterialisedContext>, ArtifactError> {
        scan::materialise_agent_context(&self.config_manager).await
    }

    async fn materialise_monitor_config(
        &self,
    ) -> Result<Option<MaterialisedMonitorConfig>, ArtifactError> {
        scan::materialise_monitor_config(&self.config_manager).await
    }

    async fn read_semantic_entity(
        &self,
        entity: SemanticEntity,
        file_path: &str,
    ) -> Result<Option<(ScanDir, SemanticTarget)>, ArtifactError> {
        scan::read_semantic_entity(&self.config_manager, entity, file_path).await
    }
}

/// The probes, for each capability. `working_copy_root`, `can_read_disk`,
/// `semantics_scan_dir` and `results_dir` are the generic
/// `impl<S: DiskSlot> ConfigManager<S>` reads, the same on both;
/// `try_resolve_file` is that capability's `ResolveWorkspaceFile` (through
/// `DiskSlot::try_resolve_file_in`, so any `S: DiskSlot` qualifies), which for
/// `ReadOnly` only reads a file when this node's root is a directory.
#[async_trait]
impl<S: DiskSlot> DiskProbe for WorkspaceManager<S> {
    fn working_copy_root(&self) -> Option<&Path> {
        self.config_manager.working_copy().map(|wc| wc.root())
    }

    fn can_read_disk(&self) -> bool {
        self.config_manager.can_read_disk()
    }

    fn semantics_scan_dir(&self) -> Result<PathBuf, ArtifactError> {
        self.config_manager.semantics_scan_dir()
    }

    fn results_dir(&self) -> PathBuf {
        self.config_manager.results_dir()
    }

    fn charts_dir(&self) -> PathBuf {
        self.config_manager.charts_dir()
    }

    fn working_copy(&self) -> Option<Arc<dyn WorkingCopySource>> {
        if !oxy_shared::workspace_fs_probe::process_owns_workspace_files() {
            return None;
        }
        let escalated = self.config_manager.escalate_to_working_copy()?;
        Some(Arc::new(self.clone().into_working_copy(escalated)))
    }

    async fn try_resolve_file(&self, file_ref: &str) -> Result<String, OxyError> {
        S::try_resolve_file_in(&self.config_manager, file_ref).await
    }
}

impl<S: Send + Sync> WorkspaceSecrets for WorkspaceManager<S> {
    fn secrets(&self) -> &dyn SecretResolver {
        &self.secrets_manager
    }
}

impl<S: Send + Sync> WorkspaceSecretWrites for WorkspaceManager<S> {
    fn secret_writer(&self) -> &dyn SecretWriter {
        &self.secrets_manager
    }
}

#[async_trait]
impl WorkingCopySource for WorkspaceManager<WorkingCopy> {
    fn workspace_path(&self) -> &Path {
        self.config_manager.workspace_path()
    }

    async fn resolve_file(&self, file_ref: &str) -> Result<String, OxyError> {
        self.config_manager.resolve_file(file_ref).await
    }

    fn semantics_scan_path(&self) -> PathBuf {
        self.config_manager.semantics_scan_path()
    }

    async fn resolve_state_dir(&self) -> Result<PathBuf, OxyError> {
        self.config_manager.resolve_state_dir().await
    }

    async fn resolve_test(&self, test_ref: &str) -> Result<TestFileConfig, OxyError> {
        self.config_manager.resolve_test(test_ref).await
    }

    async fn list_tests(&self) -> Result<Vec<PathBuf>, OxyError> {
        self.config_manager.list_tests().await
    }

    fn into_read_only(&self) -> Arc<dyn WorkspaceSource> {
        Arc::new(self.clone().into_read_only())
    }

    async fn get_results_dir(&self) -> Result<PathBuf, OxyError> {
        self.config_manager.get_results_dir().await
    }
}

/// `oxy`'s [`WorkspaceOpener`]: builds the `WorkspaceManager` the workspace
/// middleware and the background drivers build today, through
/// [`WorkspaceBuilder`]. `oxy-server` wires it.
#[derive(Debug, Clone, Copy, Default)]
pub struct OxyWorkspaceOpener;

#[async_trait]
impl WorkspaceOpener for OxyWorkspaceOpener {
    async fn open_working_copy(
        &self,
        request: OpenWorkspace<'_>,
    ) -> Result<Box<dyn OpenedWorkspace>, OpenWorkspaceError> {
        let builder = WorkspaceBuilder::new(request.workspace_id);
        let builder = match request.config {
            OpenConfig::Read {
                revision_id,
                on_missing,
            } => {
                builder
                    .with_working_copy(request.workspace_path, revision_id, on_missing)
                    .await
            }
            OpenConfig::Provided {
                config,
                revision_id,
            } => builder.with_working_copy_and_provided_config(
                request.workspace_path,
                *config,
                revision_id,
            ),
        }
        .map_err(OpenWorkspaceError::Config)?;
        let (secrets, secret_store_error) = open_secrets(request.workspace_id, request.secrets)?;
        let manager = builder
            .with_secrets_manager(secrets)
            .build()
            .await
            .map_err(OpenWorkspaceError::Build)?;
        Ok(Box::new(OxyOpenedWorkspace {
            manager,
            secret_store_error,
        }))
    }

    /// The root through [`super::resolve_workspace_path`], the resolver Slack
    /// called by hand before domain S7-3b(vi) (the nil workspace's local
    /// directory, else the row's root, not stat-ed), then
    /// [`Self::open_working_copy`] on it.
    async fn open_working_copy_by_id(
        &self,
        request: OpenWorkspaceById,
    ) -> Result<Box<dyn OpenedWorkspace>, OpenWorkspaceByIdError> {
        let OpenWorkspaceById {
            workspace_id,
            config,
            secrets,
        } = request;
        let workspace_path = super::resolve_workspace_path(workspace_id)
            .await
            .map_err(OpenWorkspaceByIdError::WorkingCopyPath)?;
        Ok(self
            .open_working_copy(OpenWorkspace {
                workspace_id,
                workspace_path: &workspace_path,
                config,
                secrets,
            })
            .await?)
    }

    async fn working_copy_path(
        &self,
        request: WorkingCopyPath<'_>,
    ) -> Result<PathBuf, WorkingCopyPathError> {
        let WorkingCopyPath {
            workspace_id,
            root,
            branch,
        } = request;
        oxy_git::workspace_path::effective_path(workspace_id, root, branch)
            .await
            .map_err(|error| WorkingCopyPathError {
                names_detached_head: branch
                    .map(str::trim)
                    .is_some_and(oxy_git::is_detached_label),
                error,
            })
    }
}

#[async_trait]
impl ReadOnlyWorkspaceOpener for OxyWorkspaceOpener {
    async fn open_read_only(
        &self,
        request: OpenReadOnly<'_>,
    ) -> Result<Arc<dyn WorkspaceSource>, OpenWorkspaceError> {
        let builder = WorkspaceBuilder::new(request.workspace_id)
            .without_working_copy(
                request.workspace_path,
                request.revision_id,
                request.on_missing,
            )
            .await
            .map_err(OpenWorkspaceError::Config)?;
        let (secrets, store_error) = open_secrets(request.workspace_id, request.secrets)?;
        // The read-only source has no `secret_store_error` to carry it, so the
        // fallback is logged here, as every `open_working_copy` caller logs it:
        // an environment-only store means missing LLM or warehouse keys, and
        // this line is what explains them.
        if let Some(error) = store_error {
            tracing::warn!(
                workspace_id = %request.workspace_id,
                error = %error,
                "read-only open: no DB secrets manager; secrets resolve from the environment only"
            );
        }
        let manager = builder
            .with_secrets_manager(secrets)
            .build()
            .await
            .map_err(OpenWorkspaceError::Build)?;
        Ok(Arc::new(manager))
    }
}

/// The secrets manager [`OpenSecrets`] names, and the store error an
/// [`IfStoreUnavailable::UseEnvironment`] fallback swallowed.
fn open_secrets(
    workspace_id: Uuid,
    secrets: OpenSecrets,
) -> Result<(SecretsManager, Option<OxyError>), OpenWorkspaceError> {
    let (withheld, if_unavailable) = match secrets {
        OpenSecrets::Environment => {
            let manager =
                SecretsManager::from_environment().map_err(OpenWorkspaceError::Secrets)?;
            return Ok((manager, None));
        }
        OpenSecrets::DatabaseWithEnvFallback {
            withheld,
            if_unavailable,
        } => (withheld, if_unavailable),
    };
    let (manager, store_error) = match (
        SecretsManager::from_database_with_env_fallback(SecretManagerService::new(workspace_id)),
        if_unavailable,
    ) {
        (Ok(manager), _) => (manager, None),
        (Err(e), IfStoreUnavailable::Fail) => return Err(OpenWorkspaceError::Secrets(e)),
        (Err(e), IfStoreUnavailable::UseEnvironment) => (
            SecretsManager::from_environment().map_err(OpenWorkspaceError::Secrets)?,
            Some(e),
        ),
    };
    let manager = if withheld.is_empty() {
        manager
    } else {
        manager.withholding(withheld)
    };
    Ok((manager, store_error))
}

/// A workspace [`OxyWorkspaceOpener`] built.
struct OxyOpenedWorkspace {
    manager: WorkspaceManager<WorkingCopy>,
    secret_store_error: Option<OxyError>,
}

impl OpenedWorkspace for OxyOpenedWorkspace {
    fn source(&self) -> Arc<dyn WorkingCopySource> {
        Arc::new(self.manager.clone())
    }

    fn secret_writes(&self) -> Arc<dyn WorkspaceSecretWrites> {
        Arc::new(self.manager.clone())
    }

    fn secret_store_error(&self) -> Option<&OxyError> {
        self.secret_store_error.as_ref()
    }

    /// What the workspace middleware inserts today: the read-only manager
    /// always, and the working-copy one only on a process that owns workspace
    /// files (`workspace_fs_probe`), so a fleet replica never hands a
    /// `WorkspaceManager<WorkingCopy>` to a handler.
    fn install(self: Box<Self>, extensions: &mut http::Extensions) {
        super::extract::publish_manager(
            extensions,
            self.manager,
            oxy_shared::workspace_fs_probe::process_owns_workspace_files(),
        );
    }
}

#[cfg(test)]
mod tests {
    //! The impls are compile-time facts; these keep them from going missing.

    use super::*;
    use crate::config::ReadOnly;

    fn source<T: WorkspaceSource + ?Sized>() {}
    fn working_copy<T: WorkingCopySource + ?Sized>() {}
    fn writes<T: WorkspaceSecretWrites + ?Sized>() {}

    #[test]
    fn both_capabilities_are_sources_and_only_the_working_copy_is_more() {
        source::<WorkspaceManager<WorkingCopy>>();
        source::<WorkspaceManager<ReadOnly>>();
        working_copy::<WorkspaceManager<WorkingCopy>>();
        writes::<WorkspaceManager<WorkingCopy>>();
        writes::<WorkspaceManager<ReadOnly>>();
        // Object-safe, so a consumer can hold `Arc<dyn _>`.
        source::<dyn WorkspaceSource>();
        working_copy::<dyn WorkingCopySource>();
    }

    /// The process-wide ownership flag, set for one test and put back on drop.
    /// nextest runs each test in its own process, and `#[serial]` keeps a plain
    /// `cargo test` from interleaving two tests that set it.
    struct OwnsFiles(bool);

    impl OwnsFiles {
        fn set(owns: bool) -> Self {
            let previous = oxy_shared::workspace_fs_probe::process_owns_workspace_files();
            oxy_shared::workspace_fs_probe::set_process_owns_workspace_files(owns);
            OwnsFiles(previous)
        }
    }

    impl Drop for OwnsFiles {
        fn drop(&mut self) {
            oxy_shared::workspace_fs_probe::set_process_owns_workspace_files(self.0);
        }
    }

    /// The refusal says whether the branch had the detached label's shape,
    /// which is what the workspace middleware answers `409` rather than `400`
    /// for: a stale label is a conflict with the workspace's state, a value
    /// that is not a label at all a bad request. (The label-shape half of
    /// `oxy-workspace-runtime`'s `only_a_well_formed_label_is_a_conflict`,
    /// here since domain S3 B1 put the resolver behind this port.) A row with
    /// no root refuses every value, so each one is a refusal.
    #[tokio::test]
    async fn only_a_well_formed_label_names_the_detached_head() {
        async fn names_detached_head(branch: Option<&str>) -> bool {
            OxyWorkspaceOpener
                .working_copy_path(WorkingCopyPath {
                    workspace_id: Uuid::nil(),
                    root: None,
                    branch,
                })
                .await
                .expect_err("a row with no root resolves no path")
                .names_detached_head
        }
        assert!(names_detached_head(Some("HEAD@abc1234")).await);
        for value in [Some("HEAD@../../etc"), Some("has@symbol"), Some(""), None] {
            assert!(!names_detached_head(value).await, "{value:?}");
        }
    }

    /// What the opener hands the middleware, over an empty working copy.
    async fn opened(dir: &Path) -> Box<OxyOpenedWorkspace> {
        std::fs::write(dir.join("config.yml"), "models: []\ndatabases: []\n")
            .expect("write config");
        let manager =
            crate::adapters::workspace::builder::WorkspaceBuilder::new(uuid::Uuid::new_v4())
                .with_working_copy(dir, None, crate::config::OnMissing::Empty)
                .await
                .expect("builder")
                .build()
                .await
                .expect("manager");
        Box::new(OxyOpenedWorkspace {
            manager,
            secret_store_error: None,
        })
    }

    /// The publish gate, driven through the real `install` (depth G5b moved it
    /// here from the workspace middleware): a process that owns no workspace
    /// files publishes the read-only manager and NO working copy, so a
    /// misclassified fleet route is refused at the extractor; a process that
    /// owns them publishes both. `oxy-workspace-runtime`'s
    /// `a_diskless_process_publishes_no_working_copy_extension` asserts the
    /// same shape over hand-built inserts; this is the one that runs the code.
    #[tokio::test]
    #[serial_test::serial]
    async fn install_publishes_the_working_copy_only_on_a_process_that_owns_files() {
        use super::super::extract::{WorkspaceManagerReadOnly, WorkspaceManagerWorkingCopy};
        use axum::extract::FromRequestParts;

        /// The state of a route declared `IdeOnly`, as the working-copy
        /// extractor requires.
        struct IdeOnlyRoute;
        impl oxy_shared::fleet_role::IdeRouterState for IdeOnlyRoute {}

        let dir = tempfile::tempdir().expect("tempdir");
        // What `install` leaves, read back the only way the key allows since
        // domain S7-3a: through the extractors.
        let installed = |owns: bool| {
            let dir = dir.path().to_path_buf();
            async move {
                let _flag = OwnsFiles::set(owns);
                let mut parts = http::Request::builder()
                    .body(())
                    .expect("request")
                    .into_parts()
                    .0;
                opened(&dir).await.install(&mut parts.extensions);
                parts
            }
        };

        let mut replica = installed(false).await;
        assert!(
            WorkspaceManagerReadOnly::from_request_parts(&mut replica, &())
                .await
                .is_ok(),
            "a diskless replica still serves read-only handlers"
        );
        assert!(
            WorkspaceManagerWorkingCopy::from_request_parts(&mut replica, &IdeOnlyRoute)
                .await
                .is_err(),
            "a diskless replica must not hand out a working copy"
        );
        // The port values (domain S7-3a) follow the same gate.
        assert!(
            oxy_config::workspace_request_values::read_only(&replica.extensions).is_some(),
            "a diskless replica publishes the read-only port value"
        );
        assert!(
            oxy_config::workspace_request_values::working_copy(&replica.extensions).is_none(),
            "a diskless replica must not publish a working-copy port value"
        );

        let mut ide = installed(true).await;
        assert!(
            WorkspaceManagerReadOnly::from_request_parts(&mut ide, &())
                .await
                .is_ok(),
            "a process that owns its files publishes the read-only manager too"
        );
        assert!(
            WorkspaceManagerWorkingCopy::from_request_parts(&mut ide, &IdeOnlyRoute)
                .await
                .is_ok(),
            "a process that owns its files publishes the working copy"
        );
        assert!(
            oxy_config::workspace_request_values::read_only(&ide.extensions).is_some()
                && oxy_config::workspace_request_values::working_copy(&ide.extensions).is_some(),
            "a process that owns its files publishes both port values"
        );
    }

    /// `open_read_only` opens the workspace with no working-copy requirement
    /// and no working-copy slot (as `without_working_copy` does): the source
    /// reads the config, and it is a `dyn WorkspaceSource`, never a working
    /// copy.
    #[tokio::test]
    async fn open_read_only_opens_the_config_without_the_requirement() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("config.yml"), "models: []\ndatabases: []\n")
            .expect("write config");
        let workspace_id = Uuid::new_v4();
        let source = OxyWorkspaceOpener
            .open_read_only(OpenReadOnly {
                workspace_id,
                workspace_path: dir.path(),
                revision_id: None,
                on_missing: crate::config::OnMissing::Empty,
                secrets: OpenSecrets::Environment,
            })
            .await
            .expect("opens");
        assert_eq!(source.workspace_id(), workspace_id);
        assert!(source.config().models.is_empty());
    }

    /// The escalation door (domain S7-3a-2): `DiskProbe::working_copy` is
    /// `None` on a process that does not own workspace files, even when the
    /// source carries a working-copy root that is a directory on this node
    /// (the read-only source the workspace middleware publishes), and `Some`
    /// only when the process owns them. A source from the read-only opener
    /// carries no slot, so it never escalates, whoever owns the files.
    #[tokio::test]
    #[serial_test::serial]
    async fn working_copy_escalates_only_on_a_process_that_owns_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("config.yml"), "models: []\ndatabases: []\n")
            .expect("write config");
        // What the middleware publishes for read-only handlers: the opened
        // working copy with the requirement dropped, the slot kept.
        let published = || async { opened(dir.path()).await.source().into_read_only() };
        let fleet = || async {
            OxyWorkspaceOpener
                .open_read_only(OpenReadOnly {
                    workspace_id: Uuid::new_v4(),
                    workspace_path: dir.path(),
                    revision_id: None,
                    on_missing: crate::config::OnMissing::Empty,
                    secrets: OpenSecrets::Environment,
                })
                .await
                .expect("opens")
        };

        {
            let _flag = OwnsFiles::set(false);
            let source = published().await;
            assert!(
                source.working_copy_root().is_some(),
                "the source does carry the root, so the gate is what refuses"
            );
            assert!(
                source.working_copy().is_none(),
                "a process that owns no workspace files never hands out a working copy"
            );
        }
        {
            let _flag = OwnsFiles::set(true);
            let source = published().await;
            let working_copy = source
                .working_copy()
                .expect("a process that owns its files escalates");
            assert_eq!(working_copy.workspace_id(), source.workspace_id());
            assert!(
                fleet().await.working_copy().is_none(),
                "the read-only opener's source has no slot to escalate from"
            );
        }
    }
}
