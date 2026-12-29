//! `pipeline_runs_one_live_control`: at most one live reset or rewind per
//! pipeline (`internal-docs/2026-12-24-airconductor-pipelines-design.md` §8.1,
//! phase 2d).
//!
//! `pipeline_control_store::start_control_run` refuses a request while one of
//! the pipeline's is live. Its check reads the live row, and when there is
//! none there is nothing to lock: two requests sent together would both
//! insert. This index refuses the second insert (`ON CONFLICT DO NOTHING`
//! there), so the database, not the check, keeps the one-live rule.
//!
//! It also serves the stall sweeper's `end_lost_controls`, whose predicate is
//! the index's: the sweep reads the live requests only, not the whole table.
//!
//! **Frozen DDL, coupled to queries.** Postgres uses a partial index only when
//! the query's predicate implies the index's, and `ON CONFLICT` names it by
//! its columns and predicate. The queries write [`LIVE_CONTROL_PREDICATE`]
//! literally; a test asserts it against this DDL. When they disagree, the fix
//! is a new migration, never an edit to this one.
//!
//! **Concurrently, outside a transaction**, as `run_isolated_index` is: page
//! commits write `pipeline_runs`, and a plain build would block them while it
//! reads the table. No reset or rewind row exists before this release, so the
//! unique build cannot fail on duplicates. A failed build leaves an `INVALID`
//! index that `IF NOT EXISTS` would skip for ever, so a leftover one is
//! dropped first.
//!
//! **Revert-safe** (`internal-docs/revert-safe-migrations.md`): the previous
//! build writes no reset or rewind rows, so the index never refuses it.
//! `down` drops it.

use oxy_migration_tolerance::concurrently;
use sea_orm::Statement;
use sea_orm_migration::prelude::*;

const INDEX: &str = "pipeline_runs_one_live_control";

/// The rows the index holds, as the queries must write them.
pub const LIVE_CONTROL_PREDICATE: &str =
    "status IN ('queued', 'running') AND kind IN ('reset', 'rewind')";

/// The index's definition. `CONCURRENTLY` is not part of it: the migration
/// adds that, and a test that builds the index inside a transaction cannot.
pub const LIVE_CONTROL_INDEX_SQL: &str = "pipeline_runs_one_live_control \
     ON pipeline_runs (app_id, environment, pipeline) \
     WHERE status IN ('queued', 'running') AND kind IN ('reset', 'rewind')";

pub struct AddPipelineRunsOneLiveControl;

/// Named by hand: `DeriveMigrationName` takes the module path.
impl MigrationName for AddPipelineRunsOneLiveControl {
    fn name(&self) -> &str {
        "m20261228_000001_add_pipeline_runs_one_live_control"
    }
}

async fn drop_if_invalid(manager: &SchemaManager<'_>) -> Result<(), DbErr> {
    let db = manager.get_connection();
    let invalid = db
        .query_one_raw(Statement::from_string(
            manager.get_database_backend(),
            format!(
                "SELECT 1 FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid \
                 WHERE c.relname = '{INDEX}' AND pg_table_is_visible(c.oid) \
                   AND NOT i.indisvalid"
            ),
        ))
        .await?;
    if invalid.is_some() {
        concurrently::execute(
            manager,
            &format!("DROP INDEX CONCURRENTLY IF EXISTS {INDEX}"),
        )
        .await?;
    }
    Ok(())
}

#[async_trait::async_trait]
impl MigrationTrait for AddPipelineRunsOneLiveControl {
    fn use_transaction(&self) -> Option<bool> {
        Some(false)
    }

    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        drop_if_invalid(manager).await?;
        concurrently::execute(
            manager,
            &format!("CREATE UNIQUE INDEX CONCURRENTLY IF NOT EXISTS {LIVE_CONTROL_INDEX_SQL}"),
        )
        .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        concurrently::execute(
            manager,
            &format!("DROP INDEX CONCURRENTLY IF EXISTS {INDEX}"),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_index_holds_exactly_the_predicate_the_queries_write() {
        assert!(
            LIVE_CONTROL_INDEX_SQL.ends_with(&format!("WHERE {LIVE_CONTROL_PREDICATE}")),
            "{LIVE_CONTROL_INDEX_SQL}"
        );
    }

    #[test]
    fn the_definition_creates_the_index_the_migration_drops() {
        assert!(LIVE_CONTROL_INDEX_SQL.starts_with(&format!("{INDEX} ON pipeline_runs ")));
    }
}
