//! `pipeline_runs.swept_at`: when the stall sweeper last queued a page for a
//! run (`internal-docs/2026-12-24-airconductor-pipelines-design.md` §11.10,
//! phase 2d).
//!
//! The sweeper queues a stalled run's next page once. If that page stalls too
//! (nothing committed since `swept_at`), the run is failed instead of queued
//! again, so a page that dead-letters every time is not retried for ever.
//!
//! **Revert-safe** (`internal-docs/revert-safe-migrations.md`): a nullable
//! column, which the previous build neither reads nor writes. `down` drops
//! it.

use sea_orm_migration::prelude::*;

pub struct AddPipelineRunSweptAt;

/// Named by hand: `DeriveMigrationName` takes the module path.
impl MigrationName for AddPipelineRunSweptAt {
    fn name(&self) -> &str {
        "m20261226_000001_add_pipeline_run_swept_at"
    }
}

/// The column.
pub const PIPELINE_RUNS_SWEPT_AT_SQL: &str =
    "ALTER TABLE pipeline_runs ADD COLUMN IF NOT EXISTS swept_at timestamptz";

#[async_trait::async_trait]
impl MigrationTrait for AddPipelineRunSweptAt {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(PIPELINE_RUNS_SWEPT_AT_SQL)
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE pipeline_runs DROP COLUMN IF EXISTS swept_at")
            .await?;
        Ok(())
    }
}
