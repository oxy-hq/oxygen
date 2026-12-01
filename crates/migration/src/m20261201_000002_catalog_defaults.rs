//! Built-in apps (`internal-docs/catalog-apps.md` §2.6).
//!
//! - `catalog_apps.is_default`: the app is installed into every org, not only
//!   the ones staff pick.
//! - `catalog_install_state`: one row per install, saying whether its store
//!   holds the catalog app's production files (`ready`), has not been
//!   provisioned yet (`needs_store`), or failed to take a release
//!   (`failed`, with the error and the build it keeps serving meanwhile).
//!
//! An install's state goes with it (`ON DELETE CASCADE` on the install and on
//! the catalog app); a pinned build that is pruned unpins it (`SET NULL`).
//!
//! Additive and revert-safe: a binary one release back never reads either.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = r#"
ALTER TABLE catalog_apps
    ADD COLUMN IF NOT EXISTS is_default BOOLEAN NOT NULL DEFAULT false;

CREATE TABLE IF NOT EXISTS catalog_install_state (
    install_id UUID PRIMARY KEY REFERENCES apps(id) ON DELETE CASCADE,
    catalog_app_id UUID NOT NULL REFERENCES apps(id) ON DELETE CASCADE,
    org_id UUID NOT NULL,
    store TEXT NOT NULL CHECK (store IN ('needs_store', 'ready', 'failed')),
    pinned_build_id UUID REFERENCES app_builds(id) ON DELETE SET NULL,
    last_error TEXT,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_catalog_install_state_catalog_app
    ON catalog_install_state (catalog_app_id);
"#;

const DOWN_SQL: &str = r#"
DROP TABLE IF EXISTS catalog_install_state;
ALTER TABLE catalog_apps DROP COLUMN IF EXISTS is_default;
"#;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared(UP_SQL).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(DOWN_SQL)
            .await?;
        Ok(())
    }
}
