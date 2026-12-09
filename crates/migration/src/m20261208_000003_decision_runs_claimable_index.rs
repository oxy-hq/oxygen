use sea_orm_migration::prelude::*;

/// A partial index over the claimable decision runs (`queued`, `running`), for the
/// lost-run sweep (DE-11): the global driver looks for lost runs in every workspace on
/// every pass, and the claimable runs are a handful of a table that keeps every run it
/// ever queued. It also serves the per-workspace close the runs list and the start route
/// run first.
///
/// **Rollback-safe**: an index only; the previous deploy neither needs nor notices it.
#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = r#"
CREATE INDEX IF NOT EXISTS idx_decision_runs_claimable
    ON decision_runs (workspace_id) WHERE status IN ('queued', 'running');
"#;

const DOWN_SQL: &str = r#"
DROP INDEX IF EXISTS idx_decision_runs_claimable;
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
