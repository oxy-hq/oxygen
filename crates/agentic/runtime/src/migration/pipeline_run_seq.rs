//! `pipeline_runs.run_seq`: a run's place among its pipeline's runs
//! (`internal-docs/2026-12-24-airconductor-pipelines-design.md` §5.4, phase 2c).
//!
//! A `replace` resource stages its rows in `<table>__aw_next`, and the fence
//! row in Airhouse records which run owns the stage. A page that starts a
//! stage takes it over only from a run with a lower sequence, so a dead run's
//! first page cannot drop a newer run's stage (airway's
//! `ResourcePage::run_seq`). The host must hand it a number that increases
//! per pipeline and never goes back: not after a run row is pruned, and not
//! after a reset.
//!
//! **One Postgres sequence for every pipeline.** A sequence only ever moves
//! forward, so it increases per pipeline as well; gaps are harmless.
//! `MAX(run_seq) + 1` would not do: it goes back once the newest run row is
//! deleted, and two run requests that race read the same maximum. A counter
//! row per pipeline would work too, at the price of a row lock on every run
//! request.
//!
//! **Revert-safe** (`internal-docs/revert-safe-migrations.md`): nothing in
//! the previous build writes `pipeline_runs` (phase 2b only created it), and a
//! column with a default is ignored by an older writer anyway. `down` drops
//! the column, then the sequence.

use sea_orm_migration::prelude::*;

pub struct AddPipelineRunSeq;

/// Named by hand: `DeriveMigrationName` takes the module path.
impl MigrationName for AddPipelineRunSeq {
    fn name(&self) -> &str {
        "m20261225_000002_add_pipeline_run_seq"
    }
}

/// The sequence every run's `run_seq` is drawn from.
pub const PIPELINE_RUN_SEQ_SQL: &str = "CREATE SEQUENCE IF NOT EXISTS pipeline_run_seq AS bigint";

/// The column, drawn from the sequence at insert.
pub const PIPELINE_RUNS_RUN_SEQ_SQL: &str = "ALTER TABLE pipeline_runs \
     ADD COLUMN IF NOT EXISTS run_seq bigint NOT NULL DEFAULT nextval('pipeline_run_seq')";

#[async_trait::async_trait]
impl MigrationTrait for AddPipelineRunSeq {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for sql in [PIPELINE_RUN_SEQ_SQL, PIPELINE_RUNS_RUN_SEQ_SQL] {
            db.execute_unprepared(sql).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for sql in [
            "ALTER TABLE pipeline_runs DROP COLUMN IF EXISTS run_seq",
            "DROP SEQUENCE IF EXISTS pipeline_run_seq",
        ] {
            db.execute_unprepared(sql).await?;
        }
        Ok(())
    }
}
