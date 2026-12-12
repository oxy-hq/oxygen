use sea_orm_migration::prelude::*;

/// `decision_runs.backtest`: a backtest run's report (ruling R-b6) — per entity and in
/// total, each compared output simulated on the window's actual inputs against its actual
/// measure, the counterfactual candidates' totals against the then-live run, and the causal
/// edges the replay leaned on. Written with the run's results, like `sensitivity`.
///
/// **Placement**: the per-entity simulated and actual values are org-derived numbers, the
/// same class as `decision_run_candidates`' metrics (a Backlog row in `data_placement.rs`,
/// belonging in the workspace's Airhouse); they sit on the run row for now, as the run's
/// other results do, and move with them.
///
/// **Rollback-safe**: one nullable column on an existing table, no default, no backfill,
/// no constraint (ruling B1). The previous deploy never reads or writes it, and a row it
/// closes leaves it null, which reads as "not a backtest".
#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = "ALTER TABLE decision_runs ADD COLUMN IF NOT EXISTS backtest JSONB";

const DOWN_SQL: &str = "ALTER TABLE decision_runs DROP COLUMN IF EXISTS backtest";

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
