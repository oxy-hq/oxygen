//! Model calls a platform surface makes on a workspace's model outside an
//! agent run and outside a custom app: the daily counts table the call gate
//! (`agentic_core::llm::LlmCallGate`) writes for them. Design:
//! `internal-docs/2026-12-11-document-intake-design.md` §5.7.
//!
//! Expand-only: one new table, which a binary from before this migration
//! never reads or writes.
//!
//! `workspace_llm_usage_daily` holds one row per workspace, source, model and
//! UTC day: counts and names, never a prompt or an answer. `source` is the
//! surface's fixed name (`world_model_proxy`). A custom app's calls are in
//! `app_llm_usage_daily` and an agent run's in its run events, so no call is
//! in two of the three. Rows go with their workspace. The primary key is the
//! only index: every read is by workspace.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS workspace_llm_usage_daily (
    workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    source TEXT NOT NULL,
    model TEXT NOT NULL,
    day DATE NOT NULL,
    calls BIGINT NOT NULL DEFAULT 0,
    failed_calls BIGINT NOT NULL DEFAULT 0,
    input_tokens BIGINT NOT NULL DEFAULT 0,
    output_tokens BIGINT NOT NULL DEFAULT 0,
    cache_read_tokens BIGINT NOT NULL DEFAULT 0,
    cache_write_tokens BIGINT NOT NULL DEFAULT 0,
    last_called_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (workspace_id, source, model, day)
);
"#;

const DOWN_SQL: &str = "DROP TABLE IF EXISTS workspace_llm_usage_daily;";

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
