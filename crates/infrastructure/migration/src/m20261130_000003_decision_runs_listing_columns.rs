use sea_orm_migration::prelude::*;

/// `decision_runs.listed_apps` and `decision_runs.series_id`: who listed a run and which
/// backtest series it belongs to, in columns of their own with indexes, so the runs list
/// and a series read stop unpacking every run's `request` JSON (review F12, F17).
///
/// * `listed_apps` — JSONB array of the slugs of the apps whose build listed the decision
///   when the run was queued (`request.apps`, or `request.shares` on a run an earlier
///   build queued). A GIN index serves `listed_apps @> '["<app>"]'`.
/// * `series_id` — the backtest series the run is a window of (`request.series.id`),
///   indexed with `workspace_id`.
///
/// Existing rows are backfilled from their request here.
///
/// **Rollback-safe**: two nullable columns on an existing table, no default, no
/// constraint; the previous deploy never reads or writes them. A run it queues leaves both
/// null, and the new deploy reads such a row through its request JSON, as before, on the
/// partial indexes below (`listed_apps IS NULL`, `series_id IS NULL` with a series in the
/// request), so it is neither hidden nor scanned for with every other run.
#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = r#"
ALTER TABLE decision_runs ADD COLUMN IF NOT EXISTS listed_apps JSONB;
ALTER TABLE decision_runs ADD COLUMN IF NOT EXISTS series_id UUID;

UPDATE decision_runs SET listed_apps = COALESCE((
    SELECT jsonb_agg(DISTINCT e ->> 'app')
      FROM jsonb_array_elements(
             CASE WHEN jsonb_typeof(request -> 'apps') = 'array' THEN request -> 'apps'
                  ELSE '[]'::jsonb END
             || CASE WHEN jsonb_typeof(request -> 'shares') = 'array' THEN request -> 'shares'
                     ELSE '[]'::jsonb END
           ) e
     WHERE e ->> 'app' IS NOT NULL
  ), '[]'::jsonb)
 WHERE listed_apps IS NULL;

UPDATE decision_runs SET series_id = (request -> 'series' ->> 'id')::uuid
 WHERE series_id IS NULL
   AND jsonb_typeof(request -> 'series') = 'object'
   AND (request -> 'series' ->> 'id') ~ '^[0-9a-fA-F-]{36}$';

CREATE INDEX IF NOT EXISTS idx_decision_runs_listed_apps
    ON decision_runs USING GIN (listed_apps jsonb_path_ops);
CREATE INDEX IF NOT EXISTS idx_decision_runs_unlisted
    ON decision_runs (workspace_id) WHERE listed_apps IS NULL;
CREATE INDEX IF NOT EXISTS idx_decision_runs_series
    ON decision_runs (workspace_id, series_id) WHERE series_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_decision_runs_series_unstamped
    ON decision_runs (workspace_id)
 WHERE series_id IS NULL AND jsonb_typeof(request -> 'series') = 'object';
"#;

const DOWN_SQL: &str = r#"
DROP INDEX IF EXISTS idx_decision_runs_series_unstamped;
DROP INDEX IF EXISTS idx_decision_runs_series;
DROP INDEX IF EXISTS idx_decision_runs_unlisted;
DROP INDEX IF EXISTS idx_decision_runs_listed_apps;
ALTER TABLE decision_runs DROP COLUMN IF EXISTS series_id;
ALTER TABLE decision_runs DROP COLUMN IF EXISTS listed_apps;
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
