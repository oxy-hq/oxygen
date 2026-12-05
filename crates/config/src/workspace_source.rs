//! The ports a domain reads a served workspace's config through, without
//! naming `oxy`'s `WorkspaceManager` (depth G4a, wave G; `G-DESIGN.md` §5).
//!
//! `oxy` implements every trait here for its `WorkspaceManager<S>`; the
//! consumers below `oxy` (`oxy-workspace-runtime`, `oxy-world-model`,
//! `oxy-surface-core`) take the **narrowest** trait they need, as `&dyn` or
//! `Arc<dyn>`. The traits are split by what a caller reads:
//!
//! | Trait | Reads |
//! | --- | --- |
//! | [`WorkspaceIdentity`] | the workspace id, the revision and the origin |
//! | [`WorkspaceConfig`] | the parsed `config.yml` ([`Config`]) |
//! | [`CompiledDefinitions`] | the compiled artifacts, by kind |
//! | [`WorkspaceScan`] | the semantic model's source and the materialised contexts |
//! | [`DiskProbe`] | whether this node holds the files, and the reads that fall back to them |
//! | [`WorkspaceSecrets`] | secrets, **read-only** |
//!
//! [`WorkspaceSource`] combines them for a caller that genuinely needs all of
//! it, with a blanket impl, so nothing implements it by hand.
//! [`WorkingCopySource`] is the working-copy-only extension: it is implemented
//! only for `WorkspaceManager<WorkingCopy>`, so a function that needs the
//! files says so in its signature and a read-only manager does not compile
//! there, exactly as the `WorkingCopy`/`ReadOnly` typestate does today.
//!
//! **Writing a secret is not on the source.** A source hands out a
//! [`SecretResolver`]; the few call sites that write take
//! [`WorkspaceSecretWrites`] explicitly. Asking what a context withholds is a
//! read ([`SecretResolver::withholds`]), so it stays on the source.
//!
//! [`WorkspaceOpener`] builds a source where a surface has none yet (the
//! workspace middleware, the background drivers); it is a required field of
//! whatever holds it, wired by `oxy-server`, never an `Option`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::secret_resolver::{SecretResolver, SecretWriter};
use async_trait::async_trait;
use uuid::Uuid;

use crate::artifacts::{
    AgentEntry, AgentRef, ArtifactError, AutomationEntry, CompiledArtifact, ContextDocuments,
    EvalTest, EvalTests, PipelineEntry, SimulationEntry,
};
use crate::error::ConfigError;
use crate::model::{Config, Database, Model};
use crate::revision_reads::{ContextGraphSources, RevisionFile, RevisionFileEntry, ServedRevision};
use crate::scan_dir::{
    MaterialisedContext, MaterialisedMonitorConfig, ScanDir, SemanticEntity, SemanticTarget,
};
use crate::test_config::TestFileConfig;
use crate::workspace_origin::{OnMissing, Origin};

/// Which workspace, at which revision, read from where.
pub trait WorkspaceIdentity: Send + Sync {
    fn workspace_id(&self) -> Uuid;
    /// The compiled revision the config was read from; `None` for the working
    /// copy.
    fn revision_id(&self) -> Option<Uuid>;
    fn origin(&self) -> Origin;
}

/// The parsed `config.yml`, and its pure lookups (databases, models,
/// integrations, branches, the timezone) as provided methods.
/// No `Send + Sync` supertrait (unlike the other ports) so `oxy`'s
/// `ConfigManager<S>` answers it for every `S`; [`WorkspaceSource`] adds both.
pub trait WorkspaceConfig {
    fn config(&self) -> &Config;

    // The lookups below moved here from `oxy_config_loader::config::ConfigManager` (depth
    // G4a), which still answers each one by delegating here.

    fn models(&self) -> &[Model] {
        &self.config().models
    }

    fn resolve_model(&self, model_name: &str) -> Result<&Model, ConfigError> {
        let model = self
            .config()
            .models
            .iter()
            .find(|m| m.name() == model_name)
            .ok_or_else(|| {
                ConfigError::Configuration(format!("Model '{model_name}' not found in config"))
            })?;
        Ok(model)
    }

    fn default_model(&self) -> Option<&str> {
        self.config().models.first().map(|m| m.name())
    }

    fn get_model_key_var(&self, model: &Model) -> Option<String> {
        model.key_var().map(|s| s.to_string())
    }

    fn list_databases(&self) -> Vec<Database> {
        self.config().databases.clone()
    }

    fn resolve_database(&self, database_name: &str) -> Result<Database, ConfigError> {
        self.config()
            .databases
            .iter()
            .find(|w| w.name == database_name)
            .cloned()
            .ok_or_else(|| {
                ConfigError::Configuration(format!(
                    "Database '{database_name}' not found in config"
                ))
            })
    }

    fn default_database_ref(&self) -> Option<&String> {
        self.config()
            .defaults
            .as_ref()
            .map(|d| d.database.as_ref())?
    }

    fn get_database_password_var(&self, database: &Database) -> Option<String> {
        match &database.database_type {
            crate::model::DatabaseType::Postgres(postgres) => postgres.password_var.clone(),
            crate::model::DatabaseType::Airhouse(airhouse) => airhouse.password_var.clone(),
            crate::model::DatabaseType::Mysql(mysql) => mysql.password_var.clone(),
            crate::model::DatabaseType::Snowflake(snowflake) => {
                snowflake.auth_type.get_password_var().cloned()
            }
            crate::model::DatabaseType::ClickHouse(clickhouse) => clickhouse.password_var.clone(),
            crate::model::DatabaseType::Redshift(redshift) => redshift.password_var.clone(),
            _ => None,
        }
    }

    fn get_integration_by_name(
        &self,
        integration_name: &str,
    ) -> Option<&crate::model::Integration> {
        self.config()
            .integrations
            .iter()
            .find(|i| i.name == integration_name)
    }

    fn list_looker_integrations(&self) -> Vec<&crate::model::Integration> {
        self.config()
            .integrations
            .iter()
            .filter(|i| matches!(i.integration_type, crate::model::IntegrationType::Looker(_)))
            .collect()
    }

    fn toast_analytics_integrations(
        &self,
    ) -> Vec<(&str, &crate::model::ToastAnalyticsIntegration)> {
        self.config()
            .integrations
            .iter()
            .filter_map(|i| match &i.integration_type {
                crate::model::IntegrationType::ToastAnalytics(t) => Some((i.name.as_str(), t)),
                _ => None,
            })
            .collect()
    }

    fn protected_branches(&self) -> Option<&[String]> {
        self.config().protected_branches.as_deref()
    }

    fn base_branch(&self) -> Option<&str> {
        self.config().base_branch.as_deref()
    }

    fn timezone(&self) -> Option<&str> {
        self.config().timezone.as_deref()
    }
}

/// The workspace's compiled artifacts, read from the revision this source
/// reads (`Origin::Compiled`), or from the working copy on a node that holds
/// it (`Origin::Disk`). Each answers what the `ConfigManager` method of the
/// same name answers.
#[async_trait]
pub trait CompiledDefinitions: Send + Sync {
    async fn automation_definition(
        &self,
        file_path: &str,
    ) -> Result<Option<serde_json::Value>, ArtifactError>;
    async fn pipeline_definition(
        &self,
        file_path: &str,
    ) -> Result<Option<serde_json::Value>, ArtifactError>;
    async fn verified_query_content(
        &self,
        file_path: &str,
    ) -> Result<Option<String>, ArtifactError>;
    async fn agent_by_ref(&self, agent_ref: &str) -> Result<Option<AgentRef>, ArtifactError>;
    async fn monitor_config(&self) -> Result<Option<serde_json::Value>, ArtifactError>;
    async fn reconcile_config(&self) -> Result<Option<serde_json::Value>, ArtifactError>;
    async fn world_model_config(&self) -> Result<Option<serde_json::Value>, ArtifactError>;
    async fn context_documents(
        &self,
        patterns: &[String],
    ) -> Result<ContextDocuments, ArtifactError>;
    async fn list_automations(&self) -> Result<Vec<AutomationEntry>, ArtifactError>;
    async fn eval_test(&self, file_path: &str) -> Result<EvalTest, ArtifactError>;
    /// The analytics agents (`.agentic.yml`) this workspace defines (domain
    /// S7-3a, for the threads and Slack agent pickers).
    async fn list_analytics_agents(&self) -> Result<Vec<AgentEntry>, ArtifactError>;
    /// The Airway pipelines (`.airway.yml`) this workspace defines.
    async fn list_pipelines(&self) -> Result<Vec<PipelineEntry>, ArtifactError>;
    /// The simulations this workspace defines.
    async fn list_simulations(&self) -> Result<Vec<SimulationEntry>, ArtifactError>;
    /// One simulation's definition, by name, or `None` when there is none.
    async fn simulation_definition(
        &self,
        name: &str,
    ) -> Result<Option<serde_json::Value>, ArtifactError>;
    /// The eval tests this workspace defines.
    async fn list_eval_tests(&self) -> Result<EvalTests, ArtifactError>;
    /// The promoted revision's compiled semantic views and topics, or
    /// [`ArtifactError::NoSource`] when this source reads the working copy
    /// (depth G5b, for the workspace-health smoke probes).
    async fn promoted_semantic_entities(
        &self,
    ) -> Result<(Vec<CompiledArtifact>, Vec<CompiledArtifact>), ArtifactError>;
    /// The revision this source reads and the commit it was compiled from
    /// (domain S7-3b(iii), for the Factory's top bar). Compiled only:
    /// [`ArtifactError::NoSource`] (retryable) when it reads none.
    async fn served_revision(&self) -> Result<ServedRevision, ArtifactError>;
    /// Every file the served revision records, sorted by path. Compiled only.
    async fn revision_files(&self) -> Result<Vec<RevisionFileEntry>, ArtifactError>;
    /// One file of the served revision, `Ok(None)` when it has none at
    /// `path`. Compiled only.
    async fn revision_file(&self, path: &str) -> Result<Option<RevisionFile>, ArtifactError>;
    /// What the Context Graph page draws, from the served revision. Compiled
    /// only.
    async fn context_graph_sources(&self) -> Result<ContextGraphSources, ArtifactError>;
}

/// The semantic model's source and the materialised contexts, as
/// `oxy_config_loader::config::scan`'s free functions of the same names answer them.
#[async_trait]
pub trait WorkspaceScan: Send + Sync {
    /// The scan for whichever source this workspace reads.
    async fn scan_dir(&self) -> Result<ScanDir, ArtifactError>;
    /// The compiled revision's scan, never the working copy's.
    async fn compiled_scan_dir(&self) -> Result<ScanDir, ArtifactError>;
    async fn materialise_agent_context(&self)
    -> Result<Option<MaterialisedContext>, ArtifactError>;
    async fn materialise_monitor_config(
        &self,
    ) -> Result<Option<MaterialisedMonitorConfig>, ArtifactError>;
    /// The scan with ONE requested view or topic of it (domain S7-3b(iii),
    /// for the semantic detail pages), or `Ok(None)` when the scan does not
    /// hold `file_path`, so the caller falls through to the disk. A working
    /// copy's path is resolved inside the workspace or refused (`None`).
    async fn read_semantic_entity(
        &self,
        entity: SemanticEntity,
        file_path: &str,
    ) -> Result<Option<(ScanDir, SemanticTarget)>, ArtifactError>;
}

/// Whether this node holds the workspace's files, and the reads that fall
/// back to them. Exposes exactly what a read-only manager can do today: the
/// generic `impl<S: DiskSlot> ConfigManager<S>` reads and the
/// `ResolveWorkspaceFile` impl for `ConfigManager<ReadOnly>`, whose fallback
/// only answers on a node whose root is a directory.
#[async_trait]
pub trait DiskProbe: Send + Sync {
    /// The working copy's root, when this source carries one. A read-only
    /// source on a node that holds the files carries it too; a source with no
    /// files answers `None`.
    fn working_copy_root(&self) -> Option<&Path>;
    /// Whether a disk read can succeed here: a working copy, on a process that
    /// owns workspace files.
    fn can_read_disk(&self) -> bool;
    /// The semantic model's directory in the working copy, or why there is
    /// none to read.
    fn semantics_scan_dir(&self) -> Result<PathBuf, ArtifactError>;
    /// Where run results are written: the working copy's state dir when it is
    /// on this node, the process state dir otherwise.
    fn results_dir(&self) -> PathBuf;
    /// Where rendered charts are written: `charts/` under the runtime state
    /// dir (domain S7-3a, for the threads and Slack chart reads).
    fn charts_dir(&self) -> PathBuf;
    /// The working copy, escalated from this source: `Some` only on a
    /// process that owns workspace files (`workspace_fs_probe`) and whose
    /// working-copy root is a directory here, `None` everywhere else (every
    /// fleet replica), whatever the source holds. The door a read-only handler
    /// uses for "the disk if there is one" (domain S7-3a-2).
    fn working_copy(&self) -> Option<Arc<dyn WorkingCopySource>>;
    /// A workspace file's text, by its workspace-relative reference: refused
    /// with a configuration error on a node that holds no files.
    async fn try_resolve_file(&self, file_ref: &str) -> Result<String, ConfigError>;
}

/// Secrets, read-only: what the config's `*_var` fields name.
pub trait WorkspaceSecrets: Send + Sync {
    fn secrets(&self) -> &dyn SecretResolver;
}

/// Everything a served workspace can be asked, for a caller that genuinely
/// needs it all. Take the narrowest trait instead when one is enough.
pub trait WorkspaceSource:
    Send
    + Sync
    + WorkspaceIdentity
    + WorkspaceConfig
    + CompiledDefinitions
    + WorkspaceScan
    + DiskProbe
    + WorkspaceSecrets
{
}

impl<T> WorkspaceSource for T where
    T: Send
        + Sync
        + WorkspaceIdentity
        + WorkspaceConfig
        + CompiledDefinitions
        + WorkspaceScan
        + DiskProbe
        + WorkspaceSecrets
        + ?Sized
{
}

/// The working-copy-only reads: implemented only for a source that holds the
/// files by requirement (`WorkspaceManager<WorkingCopy>`), so a read-only
/// source does not compile where one of these is needed.
#[async_trait]
pub trait WorkingCopySource: WorkspaceSource {
    fn workspace_path(&self) -> &Path;
    /// A workspace file's text, by its workspace-relative reference.
    async fn resolve_file(&self, file_ref: &str) -> Result<String, ConfigError>;
    fn semantics_scan_path(&self) -> PathBuf;
    async fn resolve_state_dir(&self) -> Result<PathBuf, ConfigError>;
    /// A `.test.yml` file's config, read from the working copy (`oxy test`;
    /// depth G5b, for the eval harness).
    async fn resolve_test(&self, test_ref: &str) -> Result<TestFileConfig, ConfigError>;
    /// The `.test.yml` files in the working copy (`oxy test`; domain S7-3a,
    /// for the eval harness's listing).
    async fn list_tests(&self) -> Result<Vec<PathBuf>, ConfigError>;
    /// The same workspace with the requirement dropped (the files are kept).
    fn into_read_only(&self) -> Arc<dyn WorkspaceSource>;
    /// `results/` under the working copy's state dir, created if missing
    /// (domain S7-3b(iii), for the semantic query's Parquet result).
    async fn get_results_dir(&self) -> Result<PathBuf, ConfigError>;
}

/// The write side of a workspace's secrets, for the call sites that write
/// one. Not part of [`WorkspaceSource`].
pub trait WorkspaceSecretWrites: Send + Sync {
    fn secret_writer(&self) -> &dyn SecretWriter;
}

/// Which secret store an opened workspace resolves through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenSecrets {
    /// The process environment only.
    Environment,
    /// The workspace's database store, falling back to the environment per
    /// secret, with `withheld` names refused (empty for none) whichever store
    /// answers.
    DatabaseWithEnvFallback {
        withheld: HashSet<String>,
        if_unavailable: IfStoreUnavailable,
    },
}

/// What to do when the workspace's database secret store cannot be built.
///
/// The build sites differ today, and both behaviours are kept: the preagg
/// cycle fails (an empty `{{ secrets.* }}` would rebuild every rollup against
/// the wrong warehouse), while the workspace middleware, the run-recovery
/// drivers, the custom-app gates and the workspace preview warn and continue
/// on the environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IfStoreUnavailable {
    /// Refuse to open: [`OpenWorkspaceError::Secrets`].
    Fail,
    /// Open on the environment-only store, still withholding the withheld
    /// names; [`OpenedWorkspace::secret_store_error`] says why, so the caller
    /// logs it as it does today.
    UseEnvironment,
}

/// Where an opened workspace's config comes from.
#[derive(Debug, Clone)]
pub enum OpenConfig {
    /// `config.yml` of the working copy, or of `revision_id` when it is
    /// compiled.
    Read {
        revision_id: Option<Uuid>,
        on_missing: OnMissing,
    },
    /// A config the caller already holds (the workspace preview's compiled
    /// revision), read as `revision_id`'s.
    Provided {
        config: Box<Config>,
        revision_id: Uuid,
    },
}

/// What to open: the workspace whose working copy is at `workspace_path`.
pub struct OpenWorkspace<'a> {
    pub workspace_id: Uuid,
    pub workspace_path: &'a Path,
    pub config: OpenConfig,
    pub secrets: OpenSecrets,
}

/// What to open by id alone: the workspace's ROOT working copy, whose path
/// the opener resolves itself from the workspace row (domain S7-3b(vi)), for a
/// caller that runs outside the workspace middleware and so holds no path
/// (Slack's runs and chart renders). The path is read from the database and
/// not stat-ed, exactly as `oxy`'s `resolve_workspace_path` does, so on a pod
/// that holds no working copy it names a directory that is not there; the
/// config's [`OnMissing`] decides what that reads as.
pub struct OpenWorkspaceById {
    pub workspace_id: Uuid,
    pub config: OpenConfig,
    pub secrets: OpenSecrets,
}

/// Why [`WorkspaceOpener::open_working_copy_by_id`] opened nothing: the path
/// could not be resolved, or the open itself failed. A separate error so
/// [`OpenWorkspaceError`]'s exhaustive matches stay as they are.
#[derive(Debug, thiserror::Error)]
pub enum OpenWorkspaceByIdError {
    /// The workspace's root working copy could not be resolved (no such
    /// workspace row, or the database could not be reached).
    #[error("{0}")]
    WorkingCopyPath(ConfigError),
    /// The open failed, as [`WorkspaceOpener::open_working_copy`] would.
    #[error(transparent)]
    Open(#[from] OpenWorkspaceError),
}

impl OpenWorkspaceByIdError {
    /// The error of the step that failed, unchanged.
    pub fn into_config_error(self) -> ConfigError {
        match self {
            OpenWorkspaceByIdError::WorkingCopyPath(e) => e,
            OpenWorkspaceByIdError::Open(e) => e.into_config_error(),
        }
    }
}

/// What to open read-only: the workspace whose files, if this node holds
/// them, are at `workspace_path`, with config read from `revision_id` when it
/// is compiled. The source carries no working-copy requirement, so a handler
/// handed one cannot ask for the files (domain S7-3a).
pub struct OpenReadOnly<'a> {
    pub workspace_id: Uuid,
    pub workspace_path: &'a Path,
    pub revision_id: Option<Uuid>,
    pub on_missing: OnMissing,
    pub secrets: OpenSecrets,
}

/// Which step of opening failed, so a caller can answer each as it does today
/// (the preview reports a config it cannot use differently from a store it
/// cannot reach).
#[derive(Debug, thiserror::Error)]
pub enum OpenWorkspaceError {
    /// The config could not be read or used.
    #[error("{0}")]
    Config(ConfigError),
    /// The database secret store could not be built, under
    /// [`IfStoreUnavailable::Fail`], or the environment store either.
    #[error("{0}")]
    Secrets(ConfigError),
    /// The manager could not be assembled.
    #[error("{0}")]
    Build(ConfigError),
}

impl OpenWorkspaceError {
    /// The error of the step that failed, unchanged, for a caller that
    /// answers every step the same way.
    pub fn into_config_error(self) -> ConfigError {
        match self {
            OpenWorkspaceError::Config(e)
            | OpenWorkspaceError::Secrets(e)
            | OpenWorkspaceError::Build(e) => e,
        }
    }
}

/// A workspace an opener built.
pub trait OpenedWorkspace: Send + Sync {
    /// The source, by requirement a working copy.
    fn source(&self) -> Arc<dyn WorkingCopySource>;
    /// Its secret write port.
    fn secret_writes(&self) -> Arc<dyn WorkspaceSecretWrites>;
    /// Why the database secret store was not used, when
    /// [`IfStoreUnavailable::UseEnvironment`] fell back to the environment.
    fn secret_store_error(&self) -> Option<&ConfigError>;
    /// Insert the opener's own manager types into a request's extensions,
    /// where the request extractors read them by type. This is the
    /// request-extension lookup-by-type pattern; replacing it is a follow-up
    /// after wave G.
    fn install(self: Box<Self>, extensions: &mut http::Extensions);
}

/// Which working copy a workspace's `(root, branch)` pair names: what
/// [`WorkspaceOpener::working_copy_path`] resolves. The fields of the workspace
/// row it reads, so this crate names no entity.
#[derive(Debug, Clone, Copy)]
pub struct WorkingCopyPath<'a> {
    pub workspace_id: Uuid,
    /// The workspace row's `path`: its root working copy, `None` when the row
    /// has none configured.
    pub root: Option<&'a str>,
    /// The `?branch=` the caller asked for, `None` (or blank) for the root.
    pub branch: Option<&'a str>,
}

/// Why [`WorkspaceOpener::working_copy_path`] resolved no path.
#[derive(Debug, thiserror::Error)]
#[error("{error}")]
pub struct WorkingCopyPathError {
    /// The branch asked for has the shape of the detached-HEAD label, so the
    /// refusal is a conflict with the working copy's state (it moved since the
    /// caller read it), not a malformed request.
    pub names_detached_head: bool,
    pub error: ConfigError,
}

/// Opens a workspace read-only: the opener a fleet surface holds (domain
/// S7-3a-2). Split from [`WorkspaceOpener`] by pod, so a surface state that
/// holds only this one cannot open a working copy at all: it has no method
/// that returns one. A required field of its holder, wired by `oxy-server`;
/// `oxy`'s `OxyWorkspaceOpener` is the one production implementation.
#[async_trait]
pub trait ReadOnlyWorkspaceOpener: Send + Sync {
    /// A read-only source: no working-copy requirement and no working-copy
    /// slot, so it never yields a [`WorkingCopySource`], not even through
    /// [`DiskProbe::working_copy`] on a process that owns the files. Each [`OpenSecrets`] choice behaves as in
    /// [`WorkspaceOpener::open_working_copy`], except that an
    /// [`IfStoreUnavailable::UseEnvironment`] fallback is logged by the opener
    /// (a warning naming the workspace and the store error) rather than handed
    /// back, since the source has no place to carry it.
    async fn open_read_only(
        &self,
        request: OpenReadOnly<'_>,
    ) -> Result<Arc<dyn WorkspaceSource>, OpenWorkspaceError>;
}

/// Builds a workspace source where a surface holds none yet. A required field
/// of its holder, wired by `oxy-server`; `oxy`'s `OxyWorkspaceOpener` is the
/// one production implementation.
#[async_trait]
pub trait WorkspaceOpener: Send + Sync {
    async fn open_working_copy(
        &self,
        request: OpenWorkspace<'_>,
    ) -> Result<Box<dyn OpenedWorkspace>, OpenWorkspaceError>;

    /// [`Self::open_working_copy`] on the workspace's root working copy,
    /// whose path the opener resolves from the workspace row first (domain
    /// S7-3b(vi)). The resolution stays inside the opener, so a caller never
    /// holds the path it opened; the nil workspace is local mode and resolves
    /// to the local workspace directory.
    async fn open_working_copy_by_id(
        &self,
        request: OpenWorkspaceById,
    ) -> Result<Box<dyn OpenedWorkspace>, OpenWorkspaceByIdError>;

    /// The working copy `request` names: the workspace's root, or the branch's
    /// worktree. The branch is validated before it reaches any shell-out; the
    /// detached-HEAD label resolves to the root only while the root is detached
    /// at that commit (`oxy_git::workspace_path::effective_workspace_path`, the
    /// one implementation, behind this port since domain S3 B1).
    async fn working_copy_path(
        &self,
        request: WorkingCopyPath<'_>,
    ) -> Result<PathBuf, WorkingCopyPathError>;
}
