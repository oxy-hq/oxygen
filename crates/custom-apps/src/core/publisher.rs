//! The publish saga's carrier (domain CA3): the [`Publisher`] every publish,
//! promote and rollback moves a build through, and the ports it reaches
//! the steps that run around a pointer move by, and the workspace's compiled
//! config the staging checks read (domain S2-f2a). The ports are this crate's;
//! their adapters are `oxy-api-custom-apps`', and `oxy-server` builds the
//! `Publisher` from them once, at the seam, and hands it to the surface's state,
//! its task executors and its seeds.
//!
//! Every port is required: a `Publisher` without one does not compile, so a
//! publish that would silently skip a step cannot be built.

use std::sync::Arc;

use async_trait::async_trait;
use entity::{app_builds, apps};
use oxy_shared::custom_app_environment::AppEnvironment;
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

use crate::app_migrations::oltp_install::{InstallError, InstallSummary};
use crate::app_migrations::types::MigrationError;
use crate::manifest::OltpChangesConfig;

/// The app's OLTP store at a promote: change capture on the tables the build
/// declares, and a listed catalog app's installs migrated in their own orgs.
#[async_trait]
pub trait OltpInstalls: Send + Sync {
    /// Install capture on the tables `declared` names, in the writer `app_slug`
    /// derives, and remove it from those it no longer names.
    async fn install_on_promote(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        app_slug: &str,
        declared: Option<&OltpChangesConfig>,
    ) -> Result<InstallSummary, InstallError>;

    /// Migrate every install of the catalog app `catalog_app_id` to the build
    /// `build_pk`, each in its own org; the installs that failed, by id.
    async fn migrate_installs(
        &self,
        db: &DatabaseConnection,
        catalog_app_id: Uuid,
        build_pk: Uuid,
    ) -> Vec<(Uuid, MigrationError)>;
}

/// The schedules that follow the build an environment serves.
#[async_trait]
pub trait ScheduleReconcile: Send + Sync {
    /// Production's rows, from the specs of the build a promote made live.
    /// Best-effort: the warnings, never a failure.
    async fn reconcile_production(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        workspace_id: Uuid,
        specs: &[(String, serde_json::Value)],
    ) -> Vec<String>;

    /// An environment's rows, from its switch, its state and its build.
    async fn reconcile_environment(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        environment: &AppEnvironment,
    ) -> Result<Vec<String>, DbErr>;
}

/// The event subscriptions that follow the build an environment serves.
#[async_trait]
pub trait EventReconcile: Send + Sync {
    /// Production's subscriptions at a promote or a rollback, `moved_to` the
    /// build the move made live. Best-effort: the warnings, never a failure.
    async fn reconcile_production(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        moved_to: &app_builds::Model,
    ) -> Vec<String>;

    /// An environment's subscriptions, from the build it serves.
    async fn reconcile_environment(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        environment: &AppEnvironment,
    ) -> Result<Vec<String>, DbErr>;
}

/// The function runtime's `ctx.env` cache, which a secret write drops.
pub trait EnvCache: Send + Sync {
    /// A secret of `environment` of `app_id` was set or deleted: every
    /// environment's entry for a production write, one environment's otherwise.
    fn invalidate(&self, app_id: Uuid, environment: &AppEnvironment);
}

/// The compiled `config.yml` of the revision the serve fleet reads for a
/// workspace (the promoted default-branch revision), as JSON: what a publish
/// checks a build's `nonProduction.destinations` against, and an environment's
/// warehouse overrides when they are set. `Ok(None)` when nothing compiled.
///
/// A port, not a read: the compile boundary's reader is a technology adapter
/// this domain may not name. `oxy-server` implements it over that reader's
/// port (domain S2-f2a).
#[async_trait]
pub trait CompiledWorkspaceConfig: Send + Sync {
    async fn compiled_workspace_config(
        &self,
        project_id: Uuid,
    ) -> Result<Option<serde_json::Value>, DbErr>;

    /// The workspace's secrets, which a `config.yml` database entry's
    /// credential resolves through: the store over the platform database,
    /// with the process environment as fallback. `Err` says why the store
    /// could not be opened. A port for the same reason as the read above: the
    /// secret store is a technology adapter (`oxy-platform`) this domain may
    /// not name (custom-apps split B2).
    fn workspace_secrets(
        &self,
        project_id: Uuid,
    ) -> Result<Box<dyn oxy_config::secret_resolver::SecretResolver>, String>;
}

/// What a publish, a promote and a rollback run their steps through. Cheap to
/// clone: every port is shared.
#[derive(Clone)]
pub struct Publisher {
    pub oltp: Arc<dyn OltpInstalls>,
    pub schedules: Arc<dyn ScheduleReconcile>,
    pub events: Arc<dyn EventReconcile>,
    pub env_cache: Arc<dyn EnvCache>,
    pub workspace_config: Arc<dyn CompiledWorkspaceConfig>,
}
