use sea_orm_migration::prelude::*;

/// `decision_runs.entities`: the entity keys a run simulates, pinned when it is first
/// prepared. A re-claim reads them instead of listing again, and the reach check (R35) asks
/// whether every entity the run covered is inside a caller's reach against them, not
/// against the entities the topic holds today (review F1).
///
/// **Rollback-safe**: one nullable column on an existing table, no default, no backfill,
/// no constraint. The previous deploy never reads or writes it; a run it prepares leaves it
/// null, which reads as "not pinned" (aggregates withheld from a narrowed caller, as when
/// the entities cannot be listed).
#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = "ALTER TABLE decision_runs ADD COLUMN IF NOT EXISTS entities JSONB";

const DOWN_SQL: &str = "ALTER TABLE decision_runs DROP COLUMN IF EXISTS entities";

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
