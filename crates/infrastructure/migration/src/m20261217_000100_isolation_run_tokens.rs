//! The isolated agent's run tokens (`oxy_server::isolation_run_tokens`): what
//! lets any worker's model proxy accept a run's token.
//!
//! One row per run token: the SHA-256 of the token (never the token), the run,
//! org and workspace it names, when it expires and when its run ended
//! (`revoked_at`), and the run's own model-call tally, summed in place by
//! whichever worker served each call. Rows are pruned a day after they expire.
//!
//! Control plane: ids, a hash and counts, no prompt or answer
//! (`data_placement.rs`). A new table, so revert-safe by construction.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
            CREATE TABLE IF NOT EXISTS isolation_run_tokens (
                token_hash         BYTEA PRIMARY KEY,
                run_id             TEXT NOT NULL,
                org_id             UUID NOT NULL,
                workspace_id       UUID NOT NULL,
                expires_at         TIMESTAMPTZ NOT NULL,
                revoked_at         TIMESTAMPTZ,
                calls              BIGINT NOT NULL DEFAULT 0,
                failed_calls       BIGINT NOT NULL DEFAULT 0,
                input_tokens       BIGINT NOT NULL DEFAULT 0,
                output_tokens      BIGINT NOT NULL DEFAULT 0,
                cache_read_tokens  BIGINT NOT NULL DEFAULT 0,
                cache_write_tokens BIGINT NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS isolation_run_tokens_run_id
                ON isolation_run_tokens (run_id);
            CREATE INDEX IF NOT EXISTS isolation_run_tokens_expires_at
                ON isolation_run_tokens (expires_at);
            "#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE IF EXISTS isolation_run_tokens")
            .await?;
        Ok(())
    }
}
