//! Migration 10: the page path's `epoch` and `cursor_version`, in its own
//! file so `migration.rs` stays under the size gate.

use sea_orm::DbErr;
use sea_orm_migration::prelude::*;

// An Airconductor pipeline keeps one `airway_workspace_pipeline_state` row per
// resource (`crate::pages::state`; pipelines design §5.5, §10). Two counters
// beside `version`:
//
// - `epoch` moves only when a reset or rewind runs. A page whose run started
//   under an older epoch is superseded, and the page's state save checks it in
//   its CAS (§5.2 step 7).
// - `cursor_version` moves when the incremental cursor is written: an
//   incremental page's save, a reset or a rewind. It keys a page's ledger row
//   (§5.2 step 2), so a backfill page's schema save, which moves `version`,
//   does not hide an incremental page's committed load from its replay.
//
// Both are `NOT NULL DEFAULT 0`, a metadata-only change in Postgres, and the
// previous build neither reads nor writes them, so a revert is unaffected
// (`internal-docs/revert-safe-migrations.md`). The old runner's rows keep 0.
// The entity does not carry them: only the page path reads them, by its own
// statements, so the old runner's queries are untouched.

pub(super) struct AddPageColumnsToWorkspacePipelineState;

impl MigrationName for AddPageColumnsToWorkspacePipelineState {
    fn name(&self) -> &str {
        "m20261225_000001_add_page_columns_to_airway_workspace_pipeline_state"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for AddPageColumnsToWorkspacePipelineState {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE airway_workspace_pipeline_state
                    ADD COLUMN IF NOT EXISTS epoch bigint NOT NULL DEFAULT 0,
                    ADD COLUMN IF NOT EXISTS cursor_version bigint NOT NULL DEFAULT 0",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE airway_workspace_pipeline_state
                    DROP COLUMN IF EXISTS cursor_version,
                    DROP COLUMN IF EXISTS epoch",
            )
            .await?;
        Ok(())
    }
}
