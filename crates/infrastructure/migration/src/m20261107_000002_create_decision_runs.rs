use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        // One row per run of a decision: lifecycle, the hashes that pin what it ran
        // against, its budgets and progress. `seed` is a bit-cast u64 (no unsigned
        // type in Postgres). `queued_at` is the handler's clock; `started_at` is null
        // until a worker claims the run.
        db.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS decision_runs (
                run_id uuid PRIMARY KEY,
                workspace_id uuid NOT NULL,
                revision_id uuid NOT NULL,
                decision_name text NOT NULL,
                app_slug text NULL,
                environment text NULL,
                mode text NOT NULL,
                status text NOT NULL,
                seed bigint NOT NULL,
                spec_hash text NOT NULL,
                control_schema_revision text NULL,
                module_hash text NOT NULL,
                initial_state_hash text NOT NULL,
                current_parameters_hash text NOT NULL,
                inputs_as_of jsonb NOT NULL,
                parameter_space jsonb NOT NULL,
                budgets jsonb NOT NULL,
                request jsonb NOT NULL,
                sensitivity jsonb NULL,
                batches_done integer NOT NULL DEFAULT 0,
                batches_planned integer NULL,
                partial_reason text NULL,
                detail_status text NULL,
                error text NULL,
                queued_at timestamptz NOT NULL,
                started_at timestamptz NULL,
                finished_at timestamptz NULL
            )",
        )
        .await?;
        db.execute_unprepared(
            "CREATE INDEX IF NOT EXISTS idx_decision_runs_workspace_queued \
             ON decision_runs (workspace_id, queued_at DESC)",
        )
        .await?;
        db.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS decision_run_candidates (
                run_id uuid NOT NULL REFERENCES decision_runs (run_id) ON DELETE CASCADE,
                ordinal integer NOT NULL,
                role text NOT NULL,
                parameters jsonb NOT NULL,
                scenarios_scored integer NOT NULL,
                score jsonb NOT NULL,
                metrics jsonb NOT NULL,
                vs_baseline jsonb NULL,
                PRIMARY KEY (run_id, ordinal)
            )",
        )
        .await?;
        // The resume store: the per-(candidate, scenario, metric) totals a finished
        // batch produced. Looked up per pair, never by a batch hash.
        db.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS decision_run_scenario_metrics (
                run_id uuid NOT NULL REFERENCES decision_runs (run_id) ON DELETE CASCADE,
                candidate_id integer NOT NULL,
                scenario integer NOT NULL,
                metric text NOT NULL,
                total double precision NOT NULL,
                PRIMARY KEY (run_id, candidate_id, scenario, metric)
            )",
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for t in [
            "decision_run_scenario_metrics",
            "decision_run_candidates",
            "decision_runs",
        ] {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {t}"))
                .await?;
        }
        Ok(())
    }
}
