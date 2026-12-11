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

use agentic_core::run_queue::RunQueue;
use async_trait::async_trait;
use entity::{app_builds, apps};
use oxy_shared::custom_app_environment::AppEnvironment;
use oxy_shared::read_plane::{Invalidation, RelationInvalidator};
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr};
use uuid::Uuid;

use crate::app_migrations::oltp_install::{InstallError, InstallSummary};
use crate::app_migrations::types::{Applied, DeclaredMigration, MigrationError};
use crate::manifest::OltpChangesConfig;
use crate::staging_build::StagingBuild;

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

    /// Bring one install of a listed catalog app to that catalog app's
    /// production files, in its own org: what installing, a refresh and the
    /// sweep do. Nothing for a row that is not such an install (custom-apps
    /// split C6-prep: the console's catalog installs reach the migrations
    /// through here).
    async fn migrate_new_install(
        &self,
        db: &DatabaseConnection,
        install: &apps::Model,
    ) -> Result<Applied, MigrationError>;
}

/// The build a promote applies to production's stores, and whose: the ids
/// every pending-file step of a production move takes (custom-apps split B7).
#[derive(Clone, Copy, Debug)]
pub struct PromotedBuild<'a> {
    pub app_id: Uuid,
    pub app_slug: &'a str,
    /// Whose OLTP store holds the app's production schema.
    pub org_id: Uuid,
    /// The app's workspace, whose Airhouse holds the app's own schema.
    pub workspace_id: Uuid,
    pub build_pk: Uuid,
}

/// Production's pending migration files at a promote, applied BEFORE the
/// pointer moves (invariant 1's neighbour: a failed apply leaves the previous
/// build live). The steps, not their order: every production move
/// (`move_production_audited`'s `apply_migrations`) and the promoting
/// publish's `promote` stage run them in the same order, OLTP files, then
/// change capture (`OltpInstalls::install_on_promote`), then the nudge, then
/// Airhouse files, then the catalog installs (`OltpInstalls::migrate_installs`),
/// and each maps a failure its own way.
#[async_trait]
pub trait PromoteMigrations: Send + Sync {
    /// The build's OLTP files on the app's production schema; with
    /// `captures_changes`, each file's transaction signed for the change stream.
    async fn apply_oltp(
        &self,
        db: &DatabaseConnection,
        build: PromotedBuild<'_>,
        declared: &[DeclaredMigration],
        captures_changes: bool,
    ) -> Result<Applied, MigrationError>;

    /// Nudge the change stream once capture is installed. Best effort: logged,
    /// never failing the promote.
    async fn nudge_after_install(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        captures_changes: bool,
    );

    /// The build's Airhouse files on the app's own production schema.
    async fn apply_airhouse(
        &self,
        db: &DatabaseConnection,
        build: PromotedBuild<'_>,
        declared: &[DeclaredMigration],
    ) -> Result<Applied, MigrationError>;
}

/// The migrations queued AFTER a non-production pointer moves, for the worker
/// fleet: an apply can run for minutes, and a failure is its run's, never the
/// move's. `files` is the build's declared `(oltp, airhouse)` files. The
/// warnings are the caller's: only a task that could not be queued has one.
#[async_trait]
pub trait QueuedMigrations: Send + Sync {
    /// Staging's: its Airhouse sibling and the org's OLTP staging branch, as a
    /// channels publish, a sandbox agent token's draft and a promote or
    /// rollback of staging queue them.
    async fn queue_staging(
        &self,
        db: &DatabaseConnection,
        build: StagingBuild<'_>,
        files: (&[DeclaredMigration], &[DeclaredMigration]),
    ) -> Vec<String>;

    /// A sandbox's, as a publish to it queues them: its own Airhouse sibling
    /// and its own OLTP schema (or branch), never staging's.
    async fn queue_sandbox(
        &self,
        db: &DatabaseConnection,
        build: StagingBuild<'_>,
        environment: &AppEnvironment,
        files: (&[DeclaredMigration], &[DeclaredMigration]),
    ) -> Vec<String>;
}

/// What a production move does with the build it gates
/// ([`EventGate::check`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateScope {
    /// A promote, or a promoting publish, to production.
    Ship { break_listeners: bool },
    /// Production moving back: never refused.
    Rollback,
}

/// What the event gate found. `refusals` stop a ship that did not pass
/// `--break-listeners`; `warnings` never stop anything. The caller decides
/// what a refusal does: a move refuses, a dry run lists a blocker.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GateReport {
    pub refusals: Vec<String>,
    pub warnings: Vec<String>,
}

/// The gate on shipping: the event listeners, in production and elsewhere,
/// that `target` would break by removing an event type or changing its schema
/// incompatibly. Every production move asks it before anything is migrated
/// (`production::event_gate`), and a promote's dry run previews it.
#[async_trait]
pub trait EventGate: Send + Sync {
    async fn check(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        target: &app_builds::Model,
        scope: GateScope,
    ) -> Result<GateReport, DbErr>;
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

    /// Remove every row of `environment` of `app_id`, whatever its switch: an
    /// environment's teardown, and the dev seed clearing an app. How many rows
    /// went; `Err` names the first that could not be read or removed
    /// (custom-apps split C6-prep).
    async fn retire_environment(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        app_id: Uuid,
        environment: &AppEnvironment,
    ) -> Result<usize, String>;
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

/// A notify kind a function declares in the platform's reserved namespace:
/// the kind, and the namespace's prefix (what the refusal names).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReservedKind {
    pub kind: String,
    pub prefix: &'static str,
}

/// The manifest checks a publish runs that another domain owns: the
/// notifications domain's rules for a function's `notify` kinds, the
/// manifest's `notifications` catalogue and its `widgets` (custom-apps split
/// C10b-prep). Pure: each reads the manifest and answers. A port because that
/// domain's core is not this one's to name; `oxy-server` implements it over
/// `oxy-notifications`.
pub trait ManifestChecks: Send + Sync {
    /// The first notify kind `function_spec` declares in the reserved
    /// namespace, if any.
    fn reserved_notify_kind(&self, function_spec: &serde_json::Value) -> Option<ReservedKind>;

    /// The `notifications` block: the first problem as a refusal, otherwise
    /// its warnings.
    fn notification_catalogue(
        &self,
        manifest: Option<&serde_json::Value>,
    ) -> Result<Vec<String>, crate::bundle_validation::BundleValidation>;

    /// The `widgets` block: the first problem as a refusal.
    fn widgets(
        &self,
        manifest: Option<&serde_json::Value>,
    ) -> Result<(), crate::bundle_validation::BundleValidation>;
}

/// The serve path's in-memory bundle cache, which a publish warms with the
/// files the first visit needs (custom-apps split C10b-prep). A port because
/// the cache is the serve group's; `oxy-server` implements it over that.
pub trait BundleSeed: Send + Sync {
    /// Seed one object of `build_id` of `app_id` at `rel_path`.
    fn seed(&self, app_id: Uuid, build_id: &str, rel_path: &str, bytes: bytes::Bytes);
}

/// What a publish, a promote and a rollback run their steps through. Cheap to
/// clone: every port is shared.
#[derive(Clone)]
pub struct Publisher {
    pub oltp: Arc<dyn OltpInstalls>,
    pub migrations: Arc<dyn PromoteMigrations>,
    pub queued: Arc<dyn QueuedMigrations>,
    pub event_gate: Arc<dyn EventGate>,
    pub schedules: Arc<dyn ScheduleReconcile>,
    pub events: Arc<dyn EventReconcile>,
    pub env_cache: Arc<dyn EnvCache>,
    pub workspace_config: Arc<dyn CompiledWorkspaceConfig>,
    pub manifest_checks: Arc<dyn ManifestChecks>,
    pub bundle_seed: Arc<dyn BundleSeed>,
    /// The read plane's one invalidator, which a migration or a pointer move
    /// announces through ([`Self::announce_project_wide`]).
    pub relation_invalidator: Arc<dyn RelationInvalidator>,
    /// The durable run queue a move queues the build's checks through
    /// (`crate::build_checks::task::Producer`).
    pub run_queue: Arc<dyn RunQueue<DatabaseTransaction>>,
}

impl Publisher {
    /// Tell every process's function result cache that `project_id`'s data
    /// shape or served build changed (rule 11 of the read plane). Call it
    /// after the change committed. Best effort: a failed send is logged by the
    /// invalidator and never fails the publish or the promote.
    pub async fn announce_project_wide(&self, project_id: Uuid, source: &str) {
        self.relation_invalidator
            .invalidate(Invalidation::project_wide(project_id, source))
            .await;
    }

    /// A promote's pending files, applied to production's stores in the one
    /// order every promote uses: the OLTP files, change capture on the tables
    /// the build declares, the change stream's nudge, the Airhouse files, then
    /// a listed catalog app's installs. A promoting publish and a production
    /// move both call it, before the pointer moves, and each maps the
    /// [`MigrationError`] to its own error type.
    ///
    /// **Announce rule** (read plane, rule 11): the project is announced
    /// (`migration`) once the apply is over, unless it succeeded having
    /// applied no file. A failure announces too, because it may follow files
    /// that applied and are never rolled back. The pointer move that follows
    /// announces on its own, always.
    pub async fn apply_promoted_files(
        &self,
        db: &DatabaseConnection,
        promoted: PromotedBuild<'_>,
        files: PromotedFiles<'_>,
    ) -> Result<PromotedApplied, MigrationError> {
        let result = self.apply_promoted_steps(db, promoted, files).await;
        if announces_migration(&result) {
            self.announce_project_wide(promoted.workspace_id, MIGRATION_SOURCE)
                .await;
        }
        result
    }

    async fn apply_promoted_steps(
        &self,
        db: &DatabaseConnection,
        promoted: PromotedBuild<'_>,
        files: PromotedFiles<'_>,
    ) -> Result<PromotedApplied, MigrationError> {
        let captures_changes = files.captures_changes;
        let oltp = self
            .migrations
            .apply_oltp(db, promoted, files.oltp, captures_changes)
            .await?;
        // Read after the OLTP files, so a build whose declaration cannot be
        // read still has them applied and refused with a migration's status.
        let declared = files
            .oltp_changes
            .map_err(|why| MigrationError::BadManifest(why.to_string()))?;
        let captured = self
            .oltp
            .install_on_promote(db, promoted.org_id, promoted.app_slug, declared)
            .await?;
        self.migrations
            .nudge_after_install(db, promoted.org_id, captures_changes)
            .await;
        let airhouse = self
            .migrations
            .apply_airhouse(db, promoted, files.airhouse)
            .await?;
        for summary in [oltp.summary(), captured.summary(), airhouse.summary()] {
            if !summary.is_empty() {
                tracing::info!(app_id = %promoted.app_id, build_pk = %promoted.build_pk,
                    "promote: {summary}");
            }
        }
        self.oltp
            .migrate_installs(db, promoted.app_id, promoted.build_pk)
            .await;
        Ok(PromotedApplied { oltp, airhouse })
    }
}

/// The `source` of the announcement a promote's apply makes.
pub const MIGRATION_SOURCE: &str = "migration";

/// The files [`Publisher::apply_promoted_files`] applies: where they come
/// from (the bundle a publish holds, or the stored build a move reads) is the
/// caller's.
#[derive(Clone, Copy, Debug)]
pub struct PromotedFiles<'a> {
    pub oltp: &'a [DeclaredMigration],
    pub airhouse: &'a [DeclaredMigration],
    /// Whether each OLTP file's transaction is signed for the change stream
    /// (`oltp_changes::signs` of the build's manifest).
    pub captures_changes: bool,
    /// The tables the build declares change capture on, read strictly; an
    /// `Err` is the reason, refused as a bad manifest once the OLTP files are
    /// applied.
    pub oltp_changes: Result<Option<&'a OltpChangesConfig>, &'a str>,
}

/// The files a promote applied, per store.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PromotedApplied {
    pub oltp: Applied,
    pub airhouse: Applied,
}

/// Whether an apply's result is announced: not when it succeeded and applied
/// no file (see [`Publisher::apply_promoted_files`]).
fn announces_migration(result: &Result<PromotedApplied, MigrationError>) -> bool {
    !matches!(result, Ok(a) if a.oltp.applied.is_empty() && a.airhouse.applied.is_empty())
}

#[cfg(test)]
#[path = "publisher_tests.rs"]
mod tests;
