//! Index for the staff console's isolated runs (`oxy-api-admin`'s
//! `isolation_runs`): the Claude CLI task's and the isolation probe's runs,
//! newest first.
//!
//! They are a sliver of `agentic_runs`, which holds every chat, agent and
//! pipeline run of every tenant, and no other index leads with `created_at`
//! or narrows to their `source_type`, so each read of that page scanned the
//! whole table. This one holds only the isolated runs.
//!
//! **Frozen DDL, coupled to a query.** Postgres uses a partial index only when
//! the query's predicate implies the index's, which a bound `= ANY($1)` never
//! does; the queries write [`ISOLATED_RUNS_PREDICATE`] literally, and a test
//! there asserts it against this DDL. When they disagree, the fix is a NEW
//! migration, never an edit to this one.
//!
//! **Concurrently, outside a transaction**, as `task_queue_live_status_index`
//! is: every run start, event and status change writes `agentic_runs`, and a
//! plain `CREATE INDEX` would block them all while it reads the whole table
//! (90 days of every tenant's runs). A failed concurrent build leaves an
//! `INVALID` index that `IF NOT EXISTS` would skip forever, so a leftover one
//! is dropped first. Each `CONCURRENTLY` statement goes through
//! `oxy_migration_tolerance::concurrently::execute`, so the migration session's
//! `lock_timeout` cannot cancel the build while it waits for older
//! transactions to end.
//!
//! **Rollback-safe**: an index the previous deploy ignores, and a ledger row it
//! tolerates (`tolerate_schema_ahead`). The page does not depend on it for
//! correctness, only for cost.

use oxy_migration_tolerance::concurrently;
use sea_orm::Statement;
use sea_orm_migration::prelude::*;

const INDEX: &str = "idx_agentic_runs_isolated";

/// The run kinds the index holds, as the queries must write them.
pub const ISOLATED_RUNS_PREDICATE: &str = "source_type IN ('isolation_agent', 'isolation_probe')";

/// The index's definition. `CONCURRENTLY` is not part of it: the migration
/// adds that, and a test that builds the index inside a transaction cannot.
pub const ISOLATED_RUNS_INDEX_SQL: &str = "idx_agentic_runs_isolated \
     ON agentic_runs (created_at DESC, id DESC) \
     WHERE source_type IN ('isolation_agent', 'isolation_probe')";

pub struct AddIsolatedRunsIndex;

/// Named by hand: `DeriveMigrationName` takes the module path (see
/// `AddCompileTaskBackoffIndex`).
impl MigrationName for AddIsolatedRunsIndex {
    fn name(&self) -> &str {
        "m20261219_000001_add_isolated_runs_index"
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
impl MigrationTrait for AddIsolatedRunsIndex {
    fn use_transaction(&self) -> Option<bool> {
        Some(false)
    }

    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        drop_if_invalid(manager).await?;
        concurrently::execute(
            manager,
            &format!("CREATE INDEX CONCURRENTLY IF NOT EXISTS {ISOLATED_RUNS_INDEX_SQL}"),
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
            ISOLATED_RUNS_INDEX_SQL.ends_with(&format!("WHERE {ISOLATED_RUNS_PREDICATE}")),
            "{ISOLATED_RUNS_INDEX_SQL}"
        );
    }

    /// The name the migration drops and the name the definition creates are
    /// two literals; a rename of one would leave an `INVALID` leftover in
    /// place, or a `down` that drops nothing.
    #[test]
    fn the_definition_creates_the_index_the_migration_drops() {
        assert!(ISOLATED_RUNS_INDEX_SQL.starts_with(&format!("{INDEX} ON agentic_runs ")));
    }
}
