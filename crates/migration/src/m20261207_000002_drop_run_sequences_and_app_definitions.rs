use sea_orm_migration::prelude::*;

/// Drops two tables nothing reads or writes any more: `run_sequences`
/// (`m20260312_000001_create_run_sequences_table`) and `app_definitions`
/// (`m20260606_000002_create_compile_boundary`).
///
/// `run_sequences` was the counter for `runs.run_index`; `runs` was dropped in
/// `m20260909_000001_drop_runs`, and the one remaining mention in code is a
/// comment about the compare-and-swap idiom. `app_definitions` held the
/// compiled `.app.yml`: Data Apps were retired, the compile stopped writing the
/// table with #3835 (2026-10-28), and its entity and last reader went with #3991
/// (2026-11-09), which released as 0.5.160. Every release since (0.5.161 to
/// 0.5.163) has been a revert target that neither reads nor writes it, which is
/// the precondition `internal-docs/legacy-removal.md` sets for the drop.
///
/// **Rollback-safe**: the previous binary never touches either table, so running it
/// against a schema without them is fine. Rows are not kept: `down` recreates
/// the empty tables.
#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = "\
DROP TABLE IF EXISTS run_sequences;
DROP TABLE IF EXISTS app_definitions;
";

/// The schema the two create migrations left, without `run_sequences`' seed
/// from `runs`.
const DOWN_SQL: &str = "\
CREATE TABLE IF NOT EXISTS run_sequences (
    project_id uuid NOT NULL,
    branch_id uuid NOT NULL,
    source_id varchar NOT NULL,
    last_value integer NOT NULL DEFAULT 0,
    PRIMARY KEY (project_id, branch_id, source_id)
);

CREATE TABLE IF NOT EXISTS app_definitions (
    revision_id uuid NOT NULL,
    file_path text NOT NULL,
    name text NOT NULL,
    definition jsonb NOT NULL,
    published boolean NOT NULL DEFAULT false,
    PRIMARY KEY (revision_id, file_path),
    CONSTRAINT fk_app_definitions_revision
        FOREIGN KEY (revision_id) REFERENCES revisions (revision_id) ON DELETE CASCADE
);
";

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
