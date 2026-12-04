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
    AgentRef, ArtifactError, AutomationEntry, CompiledArtifact, ContextDocuments, EvalTest,
};
use oxy_config::model::Config;
use oxy_config::scan_dir::{MaterialisedContext, MaterialisedMonitorConfig, ScanDir};
use oxy_config::test_config::TestFileConfig;
use oxy_config::workspace_origin::Origin;
use oxy_config::workspace_source::{
    CompiledDefinitions, DiskProbe, IfStoreUnavailable, OpenConfig, OpenSecrets, OpenWorkspace,
    OpenWorkspaceError, OpenedWorkspace, WorkingCopyPath, WorkingCopyPathError, WorkingCopySource,
    WorkspaceConfig, WorkspaceIdentity, WorkspaceOpener, WorkspaceScan, WorkspaceSecretWrites,
    WorkspaceSecrets, WorkspaceSource,
};
use oxy_shared::errors::OxyError;
use oxy_shared::secret_resolver::{SecretResolver, SecretWriter};
use uuid::Uuid;

use super::builder::WorkspaceBuilder;
use super::manager::WorkspaceManager;
use crate::config::{DiskSlot, ReadOnly, WorkingCopy, scan};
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

    async fn promoted_semantic_entities(
        &self,
    ) -> Result<(Vec<CompiledArtifact>, Vec<CompiledArtifact>), ArtifactError> {
        self.config_manager.promoted_semantic_entities().await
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

    fn into_read_only(&self) -> Arc<dyn WorkspaceSource> {
        Arc::new(self.clone().into_read_only())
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
        let manager = self.manager;
        let read_only: WorkspaceManager<ReadOnly> = manager.clone().into_read_only();
        extensions.insert(read_only);
        if oxy_shared::workspace_fs_probe::process_owns_workspace_files() {
            extensions.insert(manager);
        }
    }
}

#[cfg(test)]
mod tests {
    //! The impls are compile-time facts; these keep them from going missing.

    use super::*;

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
        let dir = tempfile::tempdir().expect("tempdir");

        let replica = {
            let _flag = OwnsFiles::set(false);
            let mut ext = http::Extensions::new();
            opened(dir.path()).await.install(&mut ext);
            ext
        };
        assert!(
            replica.get::<WorkspaceManager<ReadOnly>>().is_some(),
            "a diskless replica still serves read-only handlers"
        );
        assert!(
            replica.get::<WorkspaceManager<WorkingCopy>>().is_none(),
            "a diskless replica must not hand out a working copy"
        );

        let ide = {
            let _flag = OwnsFiles::set(true);
            let mut ext = http::Extensions::new();
            opened(dir.path()).await.install(&mut ext);
            ext
        };
        assert!(
            ide.get::<WorkspaceManager<ReadOnly>>().is_some(),
            "a process that owns its files publishes the read-only manager too"
        );
        assert!(
            ide.get::<WorkspaceManager<WorkingCopy>>().is_some(),
            "a process that owns its files publishes the working copy"
        );
    }
}
