//! `workspace_preview_schemas.schema_claimed_at`: a preview schema's first
//! create is claimed in a committed row before `CREATE SCHEMA` goes to
//! Airhouse, so the create runs with no control-plane transaction open (gap
//! G1, `internal-docs/postgres-session-limits.md`). A schema found present
//! under a held claim is the claim's, and the next caller records it rather
//! than refusing it as someone else's (`oxy_previews::registry`).
//!
//! Expand-only: one nullable column, so a binary from before this migration
//! keeps reading and inserting the table (it never names the column, and a
//! row it re-arms after a drop gets a new `created_at`, which outdates any
//! claim left on it). Adding a nullable column with no default rewrites no
//! rows.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = "ALTER TABLE workspace_preview_schemas \
    ADD COLUMN IF NOT EXISTS schema_claimed_at TIMESTAMPTZ;";

const DOWN_SQL: &str =
    "ALTER TABLE workspace_preview_schemas DROP COLUMN IF EXISTS schema_claimed_at;";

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
