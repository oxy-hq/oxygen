//! Model calls of a custom app, for its console: the daily counts table and
//! the pause switch. Design: `internal-docs/2026-12-11-document-intake-design.md`
//! §5.1 and §5.6.
//!
//! Expand-only: one new table and one column with a default, so a binary from
//! before this migration keeps reading and inserting `apps` (it never writes
//! usage, and never reads the switch).
//!
//! `app_llm_usage_daily` holds one row per app, function, environment, model
//! and UTC day: counts and names, never a prompt or an answer. Rows go with
//! their app. The primary key is the only index: every read is by app.
//!
//! `apps.llm_paused` is read by the host on every `ctx.llm.complete` call.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS app_llm_usage_daily (
    app_id UUID NOT NULL REFERENCES apps(id) ON DELETE CASCADE,
    function_name TEXT NOT NULL,
    environment TEXT NOT NULL,
    model TEXT NOT NULL,
    day DATE NOT NULL,
    calls BIGINT NOT NULL DEFAULT 0,
    failed_calls BIGINT NOT NULL DEFAULT 0,
    input_tokens BIGINT NOT NULL DEFAULT 0,
    output_tokens BIGINT NOT NULL DEFAULT 0,
    cache_read_tokens BIGINT NOT NULL DEFAULT 0,
    cache_write_tokens BIGINT NOT NULL DEFAULT 0,
    last_called_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (app_id, function_name, environment, model, day)
);
ALTER TABLE apps ADD COLUMN IF NOT EXISTS llm_paused BOOLEAN NOT NULL DEFAULT false;
"#;

const DOWN_SQL: &str = r#"
DROP TABLE IF EXISTS app_llm_usage_daily;
ALTER TABLE apps DROP COLUMN IF EXISTS llm_paused;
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
