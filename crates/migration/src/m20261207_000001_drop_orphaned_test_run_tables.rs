use sea_orm_migration::prelude::*;

/// Drops the five eval-run tables `m20260304_000001_create_testing_tables` created:
/// `test_run_cases`, `test_runs`, `test_project_runs`, `test_run_sequences` and
/// `test_case_human_verdicts`.
///
/// Their only writers and readers were the Developer Portal's Tests page and the
/// `/tests` routes, removed with the IDE (`internal-docs/factory-retirement.md`,
/// 2026-11-08: evals are CLI and CI only). Nothing in the tree selects from, writes to
/// or joins them any more; the entity modules went in the same change.
///
/// **Rollback-safe**: the previous binary never touches these tables either, so
/// running it against a schema without them is fine. Rows are not kept: `down`
/// recreates the empty tables.
///
/// `test_run_cases` goes first: it holds the only foreign key (to `test_runs`).
#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = "\
DROP TABLE IF EXISTS test_run_cases;
DROP TABLE IF EXISTS test_runs;
DROP TABLE IF EXISTS test_project_runs;
DROP TABLE IF EXISTS test_run_sequences;
DROP TABLE IF EXISTS test_case_human_verdicts;
";

/// The schema `m20260304_000001_create_testing_tables` left, without its seed of
/// `test_run_sequences` (the tables come back empty).
const DOWN_SQL: &str = "\
CREATE TABLE IF NOT EXISTS test_runs (
    id uuid NOT NULL PRIMARY KEY,
    source_id varchar NOT NULL,
    run_index integer NOT NULL,
    project_id uuid NOT NULL,
    name varchar NULL,
    project_run_id uuid NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_test_runs_source_run_index
    ON test_runs (source_id, run_index, project_id);
CREATE INDEX IF NOT EXISTS idx_test_runs_project_id ON test_runs (project_id);
CREATE INDEX IF NOT EXISTS idx_test_runs_project_run_id ON test_runs (project_run_id);

CREATE TABLE IF NOT EXISTS test_run_cases (
    id uuid NOT NULL PRIMARY KEY,
    test_run_id uuid NOT NULL,
    case_index integer NOT NULL,
    prompt text NOT NULL DEFAULT '',
    expected text NOT NULL DEFAULT '',
    actual_output text NULL,
    score double precision NOT NULL DEFAULT 0,
    verdict varchar NOT NULL DEFAULT 'fail',
    passing_runs integer NOT NULL DEFAULT 0,
    total_runs integer NOT NULL DEFAULT 0,
    avg_duration_ms double precision NULL,
    input_tokens integer NULL,
    output_tokens integer NULL,
    judge_reasoning json NULL,
    errors json NULL,
    created_at timestamp with time zone NOT NULL,
    CONSTRAINT fk_test_run_cases_test_run_id
        FOREIGN KEY (test_run_id) REFERENCES test_runs (id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_test_run_cases_run_id ON test_run_cases (test_run_id);
CREATE UNIQUE INDEX IF NOT EXISTS idx_test_run_cases_unique
    ON test_run_cases (test_run_id, case_index);

CREATE TABLE IF NOT EXISTS test_project_runs (
    id uuid NOT NULL PRIMARY KEY,
    project_id uuid NOT NULL,
    name varchar NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_test_project_runs_project_id ON test_project_runs (project_id);

CREATE TABLE IF NOT EXISTS test_case_human_verdicts (
    id uuid NOT NULL PRIMARY KEY,
    project_id uuid NOT NULL,
    source_id text NOT NULL,
    case_index integer NOT NULL,
    verdict varchar NOT NULL,
    run_index integer NOT NULL DEFAULT 0,
    created_at timestamp with time zone NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at timestamp with time zone NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_test_case_human_verdicts_unique
    ON test_case_human_verdicts (project_id, source_id, run_index, case_index);

CREATE TABLE IF NOT EXISTS test_run_sequences (
    project_id uuid NOT NULL,
    source_id varchar NOT NULL,
    last_value integer NOT NULL DEFAULT 0,
    PRIMARY KEY (project_id, source_id)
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
