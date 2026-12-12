//! Catalog apps (`internal-docs/catalog-apps.md`): an app built once and
//! installed into many orgs.
//!
//! - `catalog_apps`: one row per app that other orgs may install. The app
//!   itself is an ordinary `apps` row in its publisher's org, holding the
//!   builds; this row is the publisher's statement that the app is offered.
//!   An install is an `apps` row in the installing org with
//!   `source_type = 'catalog'` and `source_config = {"catalog_app_id": …}`, so
//!   it has no builds of its own.
//!
//! `app_id` references `apps` with `ON DELETE RESTRICT`: an offered app cannot
//! be deleted out from under its installs. Unlisting first is the way out, and
//! unlisting is refused while installs remain. `listed_by` is `ON DELETE SET
//! NULL`, like `apps.last_promoted_by`.
//!
//! Additive and revert-safe: a binary one release back never reads the table,
//! and it serves an install row as an unknown source (a recorded 500 for that
//! one app), which is what any unknown `source_type` does.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS catalog_apps (
    app_id UUID PRIMARY KEY REFERENCES apps(id) ON DELETE RESTRICT,
    listed_by UUID REFERENCES users(id) ON DELETE SET NULL,
    listed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_apps_catalog_installs
    ON apps ((source_config->>'catalog_app_id'))
    WHERE source_type = 'catalog';
"#;

const DOWN_SQL: &str = r#"
DROP INDEX IF EXISTS idx_apps_catalog_installs;
DROP TABLE IF EXISTS catalog_apps;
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
