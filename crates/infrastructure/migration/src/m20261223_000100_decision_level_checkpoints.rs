//! A per-entity decision run stores each finished level, so a resume does not run it again
//! (`decision_run_scenario_metrics.entity_totals`, DE-24).
//!
//! A level is one row per scenario and metric under a reserved `candidate_id` (2^30 and up),
//! with every entity's total in this column. Its rows live only while the run is open.
//!
//! **Rollback-safe**: one nullable column. The previous binary inserts without it, loads
//! only the candidate ids it asks for, and runs the levels again. A run it closes keeps its
//! level rows until retention removes the run's totals.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE decision_run_scenario_metrics \
                 ADD COLUMN IF NOT EXISTS entity_totals BYTEA NULL",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE decision_run_scenario_metrics DROP COLUMN IF EXISTS entity_totals",
            )
            .await?;
        Ok(())
    }
}
