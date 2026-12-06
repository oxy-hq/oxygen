//! The adapters of the publish saga's four ports (`oxy_custom_apps::publisher`,
//! domain CA3): each forwards to the step `oxy-api-custom-apps` has always
//! run, so a `Publisher` built from them publishes exactly as the free
//! functions did. They sit at the composition root, beside the seam that
//! builds the `Publisher` from them (`custom_apps_seams::custom_apps_publisher`),
//! since custom-apps split B7b: the publish group names none of them. No line
//! here logs, so the move changed no Sentry path.

use async_trait::async_trait;
use entity::{app_builds, apps};
use oxy_custom_apps::app_migrations::oltp_install::{InstallError, InstallSummary};
use oxy_custom_apps::app_migrations::types::MigrationError;
use oxy_custom_apps::env_resolve::resolve_function_environment;
use oxy_custom_apps::manifest::OltpChangesConfig;
use oxy_custom_apps::publisher::{EnvCache, EventReconcile, OltpInstalls, ScheduleReconcile};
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
        oxy_api_custom_apps::oltp_changes::install::install_on_promote(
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
        oxy_api_custom_apps::custom_apps_migrations::migrate_installs(db, catalog_app_id, build_pk)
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
        oxy_api_custom_apps::custom_apps_env_schedules::reconcile::reconcile_production(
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
        oxy_api_custom_apps::custom_apps_env_schedules::reconcile::reconcile_environment(
            db,
            app,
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
        oxy_api_custom_apps::custom_apps_functions::env_cache::invalidate(app_id, environment);
    }
}
