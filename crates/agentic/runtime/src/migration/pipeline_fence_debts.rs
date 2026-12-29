//! `pipeline_fence_debts`: the page fences a deleted app left in its Airhouse
//! schema, still to be cleared
//! (`internal-docs/2026-12-24-airconductor-pipelines-design.md` §5.7, §11.12).
//!
//! An app delete removes the app's pipeline state rows, runs and cron rows,
//! and nothing in Postgres names the app's Airhouse schema after that. So
//! the transaction that deletes the app writes one row here: the app's id,
//! its workspace, its slug and the environments its pipelines ran in. The
//! fence sweep (`pipeline_fence_store`) reads it once the grace period has
//! passed, clears the fence rows, and stamps `cleared_at`.
//!
//! Ids, a slug and environment names, and an error line of at most 300
//! characters: control plane (`data_placement.rs`). The fence rows themselves
//! stay in Airhouse.
//!
//! **Revert-safe** (`internal-docs/revert-safe-migrations.md`): a new table
//! the previous build never names. `down` drops it.

use sea_orm_migration::prelude::*;

pub struct CreatePipelineFenceDebts;

/// Named by hand: `DeriveMigrationName` takes the module path.
impl MigrationName for CreatePipelineFenceDebts {
    fn name(&self) -> &str {
        "m20261229_000001_create_pipeline_fence_debts"
    }
}

/// One row per deleted app whose pipelines ran. `environments` is a JSON
/// array of `app_environments.name` values.
pub const PIPELINE_FENCE_DEBTS_SQL: &str = "CREATE TABLE IF NOT EXISTS pipeline_fence_debts (
    app_id uuid PRIMARY KEY,
    workspace_id uuid NOT NULL,
    app_slug text NOT NULL,
    environments jsonb NOT NULL,
    deleted_at timestamptz NOT NULL,
    next_attempt_at timestamptz NOT NULL,
    attempts integer NOT NULL DEFAULT 0,
    last_error varchar(300),
    cleared_at timestamptz,
    abandoned_at timestamptz
)";

/// The sweep's read: open debts by when they come due.
pub const PIPELINE_FENCE_DEBTS_DUE_INDEX_SQL: &str = "CREATE INDEX IF NOT EXISTS \
     idx_pipeline_fence_debts_due \
     ON pipeline_fence_debts (next_attempt_at) \
     WHERE cleared_at IS NULL AND abandoned_at IS NULL";

#[async_trait::async_trait]
impl MigrationTrait for CreatePipelineFenceDebts {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for sql in [PIPELINE_FENCE_DEBTS_SQL, PIPELINE_FENCE_DEBTS_DUE_INDEX_SQL] {
            db.execute_unprepared(sql).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE IF EXISTS pipeline_fence_debts")
            .await
            .map(|_| ())
    }
}
