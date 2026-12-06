//! The adapter of the publish saga's `PromoteMigrations` port
//! (`oxy_custom_apps::publisher`, custom-apps split B7): each method forwards
//! to the step a production move and a promoting publish called directly
//! before, unchanged, so the saga applies exactly what it applied.
//! `oxy-server` builds the `Publisher` from it at the seam
//! (`custom_apps_seams::custom_apps_publisher`).

use async_trait::async_trait;
use oxy_custom_apps::app_migrations::types::{Applied, DeclaredMigration, MigrationError};
use oxy_custom_apps::publisher::{PromoteMigrations, PromotedBuild};
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use super::{PromoteFiles, apply_airhouse_on_promote, apply_on_promote, promote_nudge};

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
