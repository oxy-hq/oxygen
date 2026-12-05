//! The adapters of the publish saga's four ports (`oxy_custom_apps::publisher`,
//! domain CA3): each forwards to the step this crate has always run, so a
//! `Publisher` built from them publishes exactly as the free functions did.
//! `oxy-server` builds the `Publisher` from these at the seam
//! (`custom_apps_seams::custom_apps_publisher`).

use async_trait::async_trait;
use entity::{app_builds, apps};
use oxy_custom_apps::app_migrations::types::MigrationError;
use oxy_custom_apps::manifest::OltpChangesConfig;
use oxy_custom_apps::oltp_changes::install::{InstallError, InstallSummary};
use oxy_custom_apps::publisher::{EnvCache, EventReconcile, OltpInstalls, ScheduleReconcile};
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
        crate::oltp_changes::install::install_on_promote(db, org_id, app_slug, declared).await
    }

    async fn migrate_installs(
        &self,
        db: &DatabaseConnection,
        catalog_app_id: Uuid,
        build_pk: Uuid,
    ) -> Vec<(Uuid, MigrationError)> {
        crate::custom_apps_migrations::migrate_installs(db, catalog_app_id, build_pk).await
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
        crate::custom_apps_env_schedules::reconcile::reconcile_production(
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
        crate::custom_apps_env_schedules::reconcile::reconcile_environment(db, app, environment)
            .await
    }
}

/// The app events' subscription rows (`event_store::subscriptions`).
pub struct EventSubscriptionRows;

#[async_trait]
impl EventReconcile for EventSubscriptionRows {
    async fn reconcile_production(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        moved_to: &app_builds::Model,
    ) -> Vec<String> {
        oxy_custom_apps::event_store::subscriptions::reconcile_production(db, app, moved_to).await
    }

    async fn reconcile_environment(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        environment: &AppEnvironment,
    ) -> Result<Vec<String>, DbErr> {
        oxy_custom_apps::event_store::subscriptions::reconcile_environment(db, app, environment)
            .await
    }
}

/// The function runtime's one process-wide `ctx.env` cache
/// (`custom_apps_functions::env_cache`): this adapter owns no cache of its
/// own, so every `Publisher` drops the entries every function call reads.
pub struct FunctionsEnvCache;

impl EnvCache for FunctionsEnvCache {
    fn invalidate(&self, app_id: Uuid, environment: &AppEnvironment) {
        crate::custom_apps_functions::env_cache::invalidate(app_id, environment);
    }
}
