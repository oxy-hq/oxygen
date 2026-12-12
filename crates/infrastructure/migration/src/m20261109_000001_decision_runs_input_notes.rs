use sea_orm_migration::prelude::*;

/// `decision_runs.input_notes`: what a run says about its platform inputs
/// (`projection` / `forecast` / `empirical`) — sampled on its own (`independent`), fitted
/// without a censoring mask (`fitted_without_censoring`), a declared rather than learned
/// error (`declared_spread`), how many history steps stayed drawable, and how many drawn
/// values went below zero (`negative_draws`). Flags and counts about the run, not an org's
/// rows, so it sits with the run's other evidence (`inputs_as_of`, `sensitivity`) in the
/// control plane.
///
/// **Rollback-safe**: one nullable column on an existing table, no default, no backfill,
/// no constraint. The previous deploy never reads or writes it, and a row it closes leaves
/// it null, which reads as "no notes" (a run with only `custom` inputs has none either).
#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = "ALTER TABLE decision_runs ADD COLUMN IF NOT EXISTS input_notes JSONB";

const DOWN_SQL: &str = "ALTER TABLE decision_runs DROP COLUMN IF EXISTS input_notes";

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
