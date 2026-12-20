//! `apps.function_pauses`: the operator's per-function pauses and the note
//! behind the app-level switch, `{ "<function>" | "*": { scope, reason, by, at,
//! until } }`. Set by `PUT /api/customer-apps/{id}/functions-access[/{function}]`;
//! read where a function run is admitted and where a webhook delivery is
//! taken in, beside `apps.functions_paused`, which stays the app-level switch.
//!
//! Expand-only: one column with a constant default, so a binary from before
//! this migration keeps reading and inserting `apps` (it never reads the
//! pauses). Adding a column with a constant default rewrites no rows.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str =
    "ALTER TABLE apps ADD COLUMN IF NOT EXISTS function_pauses JSONB NOT NULL DEFAULT '{}'::jsonb;";

const DOWN_SQL: &str = "ALTER TABLE apps DROP COLUMN IF EXISTS function_pauses;";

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
