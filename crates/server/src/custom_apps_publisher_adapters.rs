//! The adapters of the publish saga's ports (`oxy_custom_apps::publisher`,
//! domain CA3; the three custom-apps split B7 added: `PromoteMigrations`,
//! `QueuedMigrations`, `EventGate`; and the two C10b-prep added:
//! `ManifestChecks`, `BundleSeed`): each forwards to the step
//! `oxy-api-custom-apps` has always run, so a `Publisher` built from them
//! publishes exactly as the free functions did. They sit at the composition
//! root, beside the seam that builds the `Publisher` from them
//! (`custom_apps_seams::custom_apps_publisher`), since custom-apps split B7b
//! (the first four) and B7c (B7's three): the publish group names none of
//! them. No line here logs, so the moves changed no Sentry path; the spans of
//! the steps they call (`apply_on_promote`, `apply_airhouse_on_promote`) stay
//! in `oxy-api-custom-apps`.

use async_trait::async_trait;
use entity::{app_builds, apps};
use oxy_api_custom_apps_data::app_events::gate;
use oxy_api_custom_apps_environments::custom_apps_migrations::{
    PromoteFiles, apply_airhouse_on_promote, apply_on_promote, promote_nudge,
};
use oxy_api_custom_apps_environments::custom_apps_nonproduction::staging_task::queue_staging_migrations;
use oxy_api_custom_apps_environments::custom_apps_sandboxes::publish::{
    SandboxBuild, queue_migrations,
};
use oxy_api_custom_apps_environments::task_queue::OnQueue;
use oxy_custom_apps::app_migrations::oltp_install::{InstallError, InstallSummary};
use oxy_custom_apps::app_migrations::types::{Applied, DeclaredMigration, MigrationError};
use oxy_custom_apps::bundle_validation::BundleValidation;
use oxy_custom_apps::env_resolve::resolve_function_environment;
use oxy_custom_apps::manifest::OltpChangesConfig;
use oxy_custom_apps::publisher::{
    BundleSeed, EnvCache, EventGate, EventReconcile, GateReport, GateScope, ManifestChecks,
    OltpInstalls, PromoteMigrations, PromotedBuild, QueuedMigrations, ReservedKind,
    ScheduleReconcile,
};
use oxy_custom_apps::staging_build::StagingBuild;
use oxy_custom_apps_data::event_store::subscriptions;
use oxy_shared::custom_app_environment::AppEnvironment;
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

/// Change capture through the app's writer on its org's OLTP store
/// (`oltp_changes::install`), and a catalog app's installs migrated in their
/// own orgs (`custom_apps_migrations::install`).
pub struct OltpStoreInstalls;

#[async_trait]
impl OltpInstalls for OltpStoreInstalls {
    async fn install_on_promote(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        app_slug: &str,
        declared: Option<&OltpChangesConfig>,
    ) -> Result<InstallSummary, InstallError> {
        oxy_api_custom_apps_data::oltp_changes::install::install_on_promote(
            db, org_id, app_slug, declared,
        )
        .await
    }

    async fn migrate_installs(
        &self,
        db: &DatabaseConnection,
        catalog_app_id: Uuid,
        build_pk: Uuid,
    ) -> Vec<(Uuid, MigrationError)> {
        oxy_api_custom_apps_environments::custom_apps_migrations::migrate_installs(
            db,
            catalog_app_id,
            build_pk,
        )
        .await
    }

    async fn migrate_new_install(
        &self,
        db: &DatabaseConnection,
        install: &apps::Model,
    ) -> Result<Applied, MigrationError> {
        oxy_api_custom_apps_environments::custom_apps_migrations::migrate_new_install(db, install)
            .await
    }
}

/// The environment schedules' rows (`custom_apps_env_schedules::reconcile`).
pub struct EnvScheduleRows;

#[async_trait]
impl ScheduleReconcile for EnvScheduleRows {
    async fn reconcile_production(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        workspace_id: Uuid,
        specs: &[(String, serde_json::Value)],
    ) -> Vec<String> {
        oxy_api_custom_apps_environments::custom_apps_env_schedules::reconcile::reconcile_production(
            db,
            app_id,
            workspace_id,
            specs,
        )
        .await
    }

    async fn reconcile_environment(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        environment: &AppEnvironment,
    ) -> Result<Vec<String>, DbErr> {
        oxy_api_custom_apps_environments::custom_apps_env_schedules::reconcile::reconcile_environment(
            db,
            app,
            environment,
        )
        .await
    }

    async fn retire_environment(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        app_id: Uuid,
        environment: &AppEnvironment,
    ) -> Result<usize, String> {
        oxy_api_custom_apps_environments::custom_apps_env_schedules::reconcile::retire_environment(
            db,
            workspace_id,
            app_id,
            environment,
        )
        .await
    }
}

/// The app events' subscription rows (`event_store::subscriptions`).
pub struct EventSubscriptionRows;

#[async_trait]
impl EventReconcile for EventSubscriptionRows {
    /// Production's reconcile at a promote or a rollback. `moved_to` is the
    /// build the move just made live; the rows follow the build production
    /// serves when the lock is held, so a reconcile that waited behind a newer
    /// move writes the newer build's rows, not its own. Best-effort: a failure
    /// is a publish warning, never a failed publish.
    async fn reconcile_production(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        moved_to: &app_builds::Model,
    ) -> Vec<String> {
        match reconcile_subscriptions(db, app, &AppEnvironment::Production, Some(moved_to.id)).await
        {
            Ok(warnings) => warnings,
            Err(e) => vec![subscriptions::unread_warning("production", &e)],
        }
    }

    /// An environment's reconcile: the rows the build it serves calls for,
    /// none when it serves no build (a sandbox being deleted serves none).
    async fn reconcile_environment(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        environment: &AppEnvironment,
    ) -> Result<Vec<String>, DbErr> {
        reconcile_subscriptions(db, app, environment, None).await
    }
}

/// Under the environment's subscriptions lock: resolve the build it serves now
/// (`fallback` only when it serves none and the caller names one), then make
/// its rows match. Acquire, resolve, reconcile, release, in that order: the
/// resolve runs under the lock, and once the lock is held every outcome, a
/// failed resolve included, releases it before returning (no `?` between
/// `acquire` and `release`). This sequence was the data crate's own
/// (`subscriptions::reconcile`) until custom-apps split C2; the resolve is the
/// core's (`env_resolve`), which that crate cannot name.
async fn reconcile_subscriptions(
    db: &DatabaseConnection,
    app: &apps::Model,
    environment: &AppEnvironment,
    fallback: Option<Uuid>,
) -> Result<Vec<String>, DbErr> {
    let name = environment.name();
    let lock = subscriptions::SubscriptionsLock::acquire(db, app.id, &name).await?;
    let done = match resolve_function_environment(db, app, environment).await {
        Ok(resolved) => {
            subscriptions::reconcile_locked(db, app, &name, resolved.build_id.or(fallback)).await
        }
        Err(e) => Err(e),
    };
    lock.release().await;
    done
}

/// The function runtime's one process-wide `ctx.env` cache
/// (`custom_apps_functions::env_cache`): this adapter owns no cache of its
/// own, so every `Publisher` drops the entries every function call reads.
pub struct FunctionsEnvCache;

impl EnvCache for FunctionsEnvCache {
    fn invalidate(&self, app_id: Uuid, environment: &AppEnvironment) {
        oxy_api_custom_apps_functions::custom_apps_functions::env_cache::invalidate(
            app_id,
            environment,
        );
    }
}

/// Production's OLTP schema through the app's writer (`apply_on_promote`),
/// the change stream's nudge (`promote_nudge`), and the app's own Airhouse
/// schema (`apply_airhouse_on_promote`).
pub struct StorePromoteMigrations;

#[async_trait]
impl PromoteMigrations for StorePromoteMigrations {
    async fn apply_oltp(
        &self,
        db: &DatabaseConnection,
        build: PromotedBuild<'_>,
        declared: &[DeclaredMigration],
        captures_changes: bool,
    ) -> Result<Applied, MigrationError> {
        let files = PromoteFiles {
            declared,
            captures_changes,
        };
        let PromotedBuild {
            app_id,
            app_slug,
            org_id,
            build_pk,
            ..
        } = build;
        apply_on_promote(db, app_id, app_slug, org_id, build_pk, files).await
    }

    async fn nudge_after_install(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        captures_changes: bool,
    ) {
        promote_nudge::nudge_after_install(db, org_id, captures_changes).await;
    }

    async fn apply_airhouse(
        &self,
        db: &DatabaseConnection,
        build: PromotedBuild<'_>,
        declared: &[DeclaredMigration],
    ) -> Result<Applied, MigrationError> {
        let PromotedBuild {
            app_id,
            app_slug,
            workspace_id,
            build_pk,
            ..
        } = build;
        apply_airhouse_on_promote(db, app_id, app_slug, workspace_id, build_pk, declared).await
    }
}

/// Staging's tasks (`staging_task::queue_staging_migrations`) and a
/// sandbox's (`custom_apps_sandboxes::publish::queue_migrations`), on the
/// durable task queue ([`crate::runtime_host::task_queue`]).
pub struct TaskQueuedMigrations;

#[async_trait]
impl QueuedMigrations for TaskQueuedMigrations {
    async fn queue_staging(
        &self,
        db: &DatabaseConnection,
        build: StagingBuild<'_>,
        (oltp, airhouse): (&[DeclaredMigration], &[DeclaredMigration]),
    ) -> Vec<String> {
        let queue = crate::runtime_host::task_queue();
        let on = OnQueue {
            db,
            queue: queue.as_ref(),
        };
        queue_staging_migrations(on, build, oltp, airhouse).await
    }

    async fn queue_sandbox(
        &self,
        db: &DatabaseConnection,
        built: StagingBuild<'_>,
        environment: &AppEnvironment,
        (oltp, airhouse): (&[DeclaredMigration], &[DeclaredMigration]),
    ) -> Vec<String> {
        let sandbox_build = SandboxBuild {
            app_id: built.app_id,
            app_slug: built.app_slug,
            workspace_id: built.workspace_id,
            org_id: built.org_id,
            build_pk: built.build_pk,
            environment,
        };
        let queue = crate::runtime_host::task_queue();
        let on = OnQueue {
            db,
            queue: queue.as_ref(),
        };
        queue_migrations(on, sandbox_build, oltp, airhouse).await
    }
}

/// The listeners the app's production and other environments subscribe
/// (`app_events::gate`).
pub struct ListenerEventGate;

#[async_trait]
impl EventGate for ListenerEventGate {
    async fn check(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        target: &app_builds::Model,
        scope: GateScope,
    ) -> Result<GateReport, DbErr> {
        let scope = match scope {
            GateScope::Ship { break_listeners } => gate::GateScope::Ship { break_listeners },
            GateScope::Rollback => gate::GateScope::Rollback,
        };
        let gate::GateReport { refusals, warnings } = gate::check(db, app, target, scope).await?;
        Ok(GateReport { refusals, warnings })
    }
}

/// The notifications domain's manifest rules (`oxy-notifications`: a
/// function's reserved `notify` kinds, the `notifications` catalogue, the
/// `widgets` block), as the publish pipeline ran them before custom-apps split
/// C10b-prep: each problem becomes the same `BundleValidation` refusal.
pub struct NotificationManifestChecks;

impl ManifestChecks for NotificationManifestChecks {
    fn reserved_notify_kind(&self, function_spec: &serde_json::Value) -> Option<ReservedKind> {
        use oxy_notifications::input::{RESERVED_KIND_PREFIX, reserved_kinds_declared};
        let kind = reserved_kinds_declared(function_spec).into_iter().next()?;
        Some(ReservedKind {
            kind,
            prefix: RESERVED_KIND_PREFIX,
        })
    }

    fn notification_catalogue(
        &self,
        manifest: Option<&serde_json::Value>,
    ) -> Result<Vec<String>, BundleValidation> {
        oxy_notifications::catalog::validate::check(manifest)
            .map_err(|p| BundleValidation::new(p.check, p.message, p.remediation))
    }

    fn widgets(&self, manifest: Option<&serde_json::Value>) -> Result<(), BundleValidation> {
        oxy_notifications::widgets::validate::check(manifest)
            .map_err(|p| BundleValidation::new(p.check, p.message, p.remediation))
    }
}

/// The serve path's bundle LRU (`custom_apps_bundle_cache::seed`), which a
/// publish warms for the first visit (custom-apps split C10b-prep).
pub struct ServeBundleSeed;

impl BundleSeed for ServeBundleSeed {
    fn seed(&self, app_id: Uuid, build_id: &str, rel_path: &str, bytes: axum::body::Bytes) {
        oxy_api_custom_apps_serve::bundle_cache::seed(app_id, build_id, rel_path, bytes);
    }
}
