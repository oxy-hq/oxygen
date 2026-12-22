//! A decision run records when its inputs were read (`decision_runs.issued_at`).
//!
//! A run with `record_forecasts: true` records its baseline's outputs into
//! Airdynamic, and its step `k` lands `k` steps after the period holding this
//! instant (plan 4, Call 64). The executor pins it with the run's other inputs.
//!
//! One nullable column on a control-plane table, so a revert is safe: the
//! previous binary neither reads nor writes it.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE decision_runs ADD COLUMN IF NOT EXISTS issued_at TIMESTAMPTZ NULL",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE decision_runs DROP COLUMN IF EXISTS issued_at")
            .await?;
        Ok(())
    }
}
