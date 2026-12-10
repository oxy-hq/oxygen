use sea_orm_migration::prelude::*;

/// `decision_runs.claim_epoch`: the queue claim (`agentic_task_queue.claim_epoch`) of the
/// attempt that holds the run (DE-07). A claim moves it up and never down, and every write
/// an attempt makes (its pin, progress, checkpoints, terminal write) requires it to still
/// be its own, so an attempt whose claim was taken over cannot mix its reads into the
/// re-claim's answer.
///
/// **Rollback-safe**: one nullable column on an existing table, no default, no backfill,
/// no constraint. The previous deploy never reads or writes it and runs unfenced, as before
/// this column. A row it claims keeps the value a newer deploy wrote, and epochs only go up,
/// so rolling forward again fences from the next claim on.
#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = "ALTER TABLE decision_runs ADD COLUMN IF NOT EXISTS claim_epoch BIGINT";

const DOWN_SQL: &str = "ALTER TABLE decision_runs DROP COLUMN IF EXISTS claim_epoch";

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
