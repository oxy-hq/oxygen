//! `pipeline_runs` and `pipeline_pages`: the run record and the page record of
//! an Airconductor pipeline (`internal-docs/2026-12-24-airconductor-pipelines-design.md`
//! §10, phase 2b).
//!
//! **What they hold, and what they never hold.** A run row is what Oxy needs
//! to schedule, resume and show a run: its status, kind and trigger, counts,
//! the current resource, chunk and page, the backfill window, the resume
//! cursor of a backfill chunk and an error code. A page row is one page's
//! identity, its `load_id`, rows per table, timing and status. Counts and ids
//! are signals, and a cursor is a checkpoint, so both tables are control plane
//! (`data_placement.rs`). Records, normalized rows, the page ledger and the
//! page fence live in the app's Airhouse schema and never come here.
//!
//! `error_text` is at most 300 characters, so a writer cannot drift into org
//! data: it keeps a code and a scrubbed line, and the full error stays in the
//! function's invocation log. The cursor limit (4 KiB by default, 16 KiB at
//! most, §5.3) is the host's, checked on the page before anything is saved
//! (§5.2 step 4). It is not repeated here: a schema cap that measured the
//! cursor differently from the host would fail a save after the page's load
//! had committed, and every replay of it the same way.
//!
//! **One live run per pipeline and kind.** `pipeline_runs_one_live` lets one
//! incremental and one backfill run be `queued` or `running` at a time
//! (§5.6). A reset or a rewind is not a live run of that kind.
//!
//! **Nothing writes them in this release.** The page executor that does is
//! phase 2c. The tables are new, so their indexes are built the plain way in
//! the same migration: nothing reads or writes them yet.
//!
//! **Revert-safe** (`internal-docs/revert-safe-migrations.md`): two new tables
//! the previous build never names. `down` drops them, pages first.
//!
//! **Not here: the state rows.** A pipeline's cursor per resource reuses
//! `airway_workspace_pipeline_state`, one row per resource, and its new
//! `epoch` and `cursor_version` columns belong to the Airway migrator (§10).
//! They come with the page executor that reads them (phase 2c).

use sea_orm_migration::prelude::*;

pub struct CreatePipelineRuns;

/// Named by hand: `DeriveMigrationName` takes the module path (see
/// `AddCompileTaskBackoffIndex`).
impl MigrationName for CreatePipelineRuns {
    fn name(&self) -> &str {
        "m20261225_000001_create_pipeline_runs"
    }
}

/// The run record. `kind` and `status` are the design's sets (§10).
pub const PIPELINE_RUNS_SQL: &str = "CREATE TABLE IF NOT EXISTS pipeline_runs (
    id uuid PRIMARY KEY,
    workspace_id uuid NOT NULL,
    app_id uuid NOT NULL,
    environment text NOT NULL,
    pipeline text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('incremental', 'backfill', 'reset', 'rewind')),
    trigger text NOT NULL,
    status text NOT NULL,
    epochs_at_start jsonb NOT NULL,
    coalesced_fires integer NOT NULL DEFAULT 0,
    pages_done integer NOT NULL DEFAULT 0,
    rows_by_table jsonb NOT NULL DEFAULT '{}',
    current_resource text,
    current_chunk integer,
    chunk_count integer,
    current_page_seq integer NOT NULL DEFAULT 0,
    backfill_from timestamptz,
    backfill_to timestamptz,
    backfill_period text,
    resume_cursor jsonb,
    resume_version bigint NOT NULL DEFAULT 0,
    error_code text,
    error_text varchar(300),
    started_at timestamptz,
    finished_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now()
)";

/// A pipeline's runs, newest first: the run list and the admin view.
pub const PIPELINE_RUNS_LIST_INDEX_SQL: &str = "CREATE INDEX IF NOT EXISTS \
     idx_pipeline_runs_pipeline_created \
     ON pipeline_runs (app_id, environment, pipeline, created_at DESC)";

/// At most one live incremental and one live backfill run per pipeline
/// (§5.6). A run request that meets it joins the live run or is refused.
pub const PIPELINE_RUNS_ONE_LIVE_INDEX_SQL: &str = "CREATE UNIQUE INDEX IF NOT EXISTS \
     pipeline_runs_one_live \
     ON pipeline_runs (app_id, environment, pipeline, kind) \
     WHERE status IN ('queued', 'running') AND kind IN ('incremental', 'backfill')";

/// The page record, one row per page task; kept 30 days by its writer.
pub const PIPELINE_PAGES_SQL: &str = "CREATE TABLE IF NOT EXISTS pipeline_pages (
    run_id uuid NOT NULL REFERENCES pipeline_runs (id) ON DELETE CASCADE,
    resource text NOT NULL,
    chunk integer NOT NULL DEFAULT 0,
    page_seq integer NOT NULL,
    load_id uuid NOT NULL,
    task_id uuid,
    rows_by_table jsonb NOT NULL DEFAULT '{}',
    status text NOT NULL,
    started_at timestamptz NOT NULL,
    finished_at timestamptz,
    PRIMARY KEY (run_id, resource, chunk, page_seq)
)";

#[async_trait::async_trait]
impl MigrationTrait for CreatePipelineRuns {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for sql in [
            PIPELINE_RUNS_SQL,
            PIPELINE_RUNS_LIST_INDEX_SQL,
            PIPELINE_RUNS_ONE_LIVE_INDEX_SQL,
            PIPELINE_PAGES_SQL,
        ] {
            db.execute_unprepared(sql).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for sql in [
            "DROP TABLE IF EXISTS pipeline_pages",
            "DROP TABLE IF EXISTS pipeline_runs",
        ] {
            db.execute_unprepared(sql).await?;
        }
        Ok(())
    }
}
