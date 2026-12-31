//! `pipeline_runs.last_page_*`: the latest failed attempt of a run's page
//! (`internal-docs/2026-12-24-airconductor-pipelines-design.md` §10, §11.8).
//!
//! A page that fails and is retried leaves its run live, so the run's own
//! `error_code` stays empty until the last attempt fails. Before these
//! columns the error of a retried page was only on its queue row, which the
//! pipeline status route does not read. Each failed attempt now writes its
//! code, its scrubbed line (the 300 characters `error_text` keeps, credentials
//! redacted), the resource, the attempt and when, and the status shows them.
//! Nothing here is org data: a code, a capped line, a resource name, a count
//! and a time.
//!
//! **Revert-safe** (`internal-docs/revert-safe-migrations.md`): nullable
//! columns the previous build neither reads nor writes. `down` drops them.

use sea_orm_migration::prelude::*;

pub struct AddPipelineRunLastPageError;

/// Named by hand: `DeriveMigrationName` takes the module path.
impl MigrationName for AddPipelineRunLastPageError {
    fn name(&self) -> &str {
        "m20261231_000001_add_pipeline_run_last_page_error"
    }
}

/// The columns.
pub const PIPELINE_RUNS_LAST_PAGE_ERROR_SQL: &str = "ALTER TABLE pipeline_runs \
     ADD COLUMN IF NOT EXISTS last_page_error_code text, \
     ADD COLUMN IF NOT EXISTS last_page_error_text varchar(300), \
     ADD COLUMN IF NOT EXISTS last_page_error_resource text, \
     ADD COLUMN IF NOT EXISTS last_page_error_attempt integer, \
     ADD COLUMN IF NOT EXISTS last_page_error_at timestamptz";

#[async_trait::async_trait]
impl MigrationTrait for AddPipelineRunLastPageError {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(PIPELINE_RUNS_LAST_PAGE_ERROR_SQL)
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE pipeline_runs \
                 DROP COLUMN IF EXISTS last_page_error_code, \
                 DROP COLUMN IF EXISTS last_page_error_text, \
                 DROP COLUMN IF EXISTS last_page_error_resource, \
                 DROP COLUMN IF EXISTS last_page_error_attempt, \
                 DROP COLUMN IF EXISTS last_page_error_at",
            )
            .await?;
        Ok(())
    }
}
