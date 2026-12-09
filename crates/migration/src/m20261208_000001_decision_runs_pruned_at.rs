use sea_orm_migration::prelude::*;

/// `decision_runs.metrics_pruned_at` and `decision_runs.detail_pruned_at`: when decision
/// retention (DE-12) removed a finished run's per-scenario totals
/// (`decision_run_scenario_metrics`) and its Airhouse detail (`oxy_decision.run_detail`).
/// A marker, so a prune is idempotent and a reader can tell "removed" from "never had".
///
/// The partial indexes serve the prunes' scans: finished runs not yet pruned, oldest
/// first.
///
/// **Rollback-safe**: two nullable columns on an existing table, no default, no
/// constraint; the previous binary never reads or writes them. It prunes nothing, and it
/// shows a pruned run's detail as empty with the `detail_status` the prune wrote
/// (`unavailable: pruned after N days`), and its search trace as one unfinished round with
/// no entries.
#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = r#"
ALTER TABLE decision_runs ADD COLUMN IF NOT EXISTS metrics_pruned_at TIMESTAMPTZ;
ALTER TABLE decision_runs ADD COLUMN IF NOT EXISTS detail_pruned_at TIMESTAMPTZ;
CREATE INDEX IF NOT EXISTS idx_decision_runs_metrics_unpruned
    ON decision_runs (finished_at) WHERE metrics_pruned_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_decision_runs_detail_unpruned
    ON decision_runs (workspace_id, finished_at) WHERE detail_pruned_at IS NULL;
"#;

const DOWN_SQL: &str = r#"
DROP INDEX IF EXISTS idx_decision_runs_detail_unpruned;
DROP INDEX IF EXISTS idx_decision_runs_metrics_unpruned;
ALTER TABLE decision_runs DROP COLUMN IF EXISTS detail_pruned_at;
ALTER TABLE decision_runs DROP COLUMN IF EXISTS metrics_pruned_at;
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
