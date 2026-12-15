//! `apps.functions_paused`: an operator's switch that stops one custom app's
//! functions (G3), the per-app twin of the org-wide `pause_app_functions`
//! flag. Set by `PUT /api/customer-apps/{id}/functions-access`; read where a
//! function run is admitted and where a webhook delivery is taken in.
//!
//! Expand-only: one column with a default, so a binary from before this
//! migration keeps reading and inserting `apps` (it never reads the switch).
//! Adding a column with a constant default rewrites no rows.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str =
    "ALTER TABLE apps ADD COLUMN IF NOT EXISTS functions_paused BOOLEAN NOT NULL DEFAULT false;";

const DOWN_SQL: &str = "ALTER TABLE apps DROP COLUMN IF EXISTS functions_paused;";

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
