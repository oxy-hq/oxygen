//! The adapter of the publish saga's `QueuedMigrations` port
//! (`oxy_custom_apps::publisher`, custom-apps split B7): each method forwards
//! to the queue a publish and a promote of staging called directly before,
//! unchanged, so the saga queues exactly what it queued. `oxy-server` builds
//! the `Publisher` from it at the seam
//! (`custom_apps_seams::custom_apps_publisher`).

use async_trait::async_trait;
use oxy_custom_apps::app_migrations::types::DeclaredMigration;
use oxy_custom_apps::publisher::QueuedMigrations;
use oxy_custom_apps::staging_build::StagingBuild;
use oxy_shared::custom_app_environment::AppEnvironment;
use sea_orm::DatabaseConnection;

use super::staging_task::queue_staging_migrations;
use crate::custom_apps_sandboxes::publish::{SandboxBuild, queue_migrations};

/// Staging's tasks (`staging_task::queue_staging_migrations`) and a
/// sandbox's (`custom_apps_sandboxes::publish::queue_migrations`), on the
/// durable task queue.
pub struct TaskQueuedMigrations;

#[async_trait]
impl QueuedMigrations for TaskQueuedMigrations {
    async fn queue_staging(
        &self,
        db: &DatabaseConnection,
        build: StagingBuild<'_>,
        (oltp, airhouse): (&[DeclaredMigration], &[DeclaredMigration]),
    ) -> Vec<String> {
        queue_staging_migrations(db, build, oltp, airhouse).await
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
        queue_migrations(db, sandbox_build, oltp, airhouse).await
    }
}
