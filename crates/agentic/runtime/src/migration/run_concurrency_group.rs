//! `agentic_runs.app_scope`, `concurrency_key` and `concurrency_max`, and the
//! index that counts a concurrency group's leased runs
//! (`internal-docs/2026-12-21-app-task-groups-design.md` §3.1).
//!
//! **The columns.** A custom-app function run names its app environment
//! (`app_scope`, `<app_id>/<environment>`) and, when its function is in a
//! concurrency group, the group (`concurrency_key`, `<app_scope>/<group>`) and
//! the number of the group's runs that may be leased at once
//! (`concurrency_max`, from the build that queued it). The selection and the
//! lease read the group from the row (`oxy_airconductor::crud::groups`), so
//! neither reads a manifest. NULL is no group, and every row written before
//! the writers ship is NULL, so this migration changes no behaviour.
//!
//! **`idx_agentic_runs_group_leased (concurrency_key) WHERE` a root in a
//! group holds a driver lease.** A group's places are counted by counting its
//! leased roots, at each selection that finds one of its runs pending and in
//! the lease's own transaction. Only leased roots are in it, so it is bounded
//! by what is running and not by the retention window, as
//! `idx_agentic_runs_leased_roots` is; the design note's predicate had no
//! lease term, and with one every finished run of a group would stay in the
//! index for 90 days for no reader.
//!
//! **Frozen DDL, coupled to a query**: a partial index is used only when the
//! query implies its predicate, so `crud::groups` spells each of its three
//! terms (`the_count_implies_the_indexs_predicate` there).
//!
//! **Revert-safe** (`internal-docs/revert-safe-migrations.md`): nullable
//! columns with no default rewrite nothing and take the table's lock for an
//! instant; the previous build neither reads nor writes them, and ignores the
//! index. **Concurrently, outside a transaction**, through
//! `oxy_migration_tolerance::concurrently::execute`, a leftover `INVALID`
//! index dropped first (see `task_queue_scaling_indexes`).
//!
//! **`app_scope` is shared** with the app hold (`AddQueueAppHolds`,
//! `m20261221_000002`, PR #5478), which adds the same column, `TEXT`, in the
//! same `<app_id>/<environment>` form. Both add it `IF NOT EXISTS`, so either
//! may run first, and neither `down` drops it: the other may still read it.

use oxy_migration_tolerance::concurrently;
use sea_orm::Statement;
use sea_orm_migration::prelude::*;

const INDEX: &str = "idx_agentic_runs_group_leased";

/// The index's definition. `CONCURRENTLY` is not part of it: the migration
/// adds that, and a test that builds it inside a transaction cannot.
const GROUP_LEASED_INDEX_SQL: &str = "idx_agentic_runs_group_leased \
     ON agentic_runs (concurrency_key) \
     WHERE concurrency_key IS NOT NULL AND parent_run_id IS NULL AND driver_id IS NOT NULL";

const COLUMNS_SQL: &str = "ALTER TABLE agentic_runs \
     ADD COLUMN IF NOT EXISTS app_scope TEXT, \
     ADD COLUMN IF NOT EXISTS concurrency_key TEXT, \
     ADD COLUMN IF NOT EXISTS concurrency_max INTEGER";

pub struct AddRunConcurrencyGroup;

/// Named by hand: `DeriveMigrationName` takes the module path (see
/// `AddCompileTaskBackoffIndex`).
impl MigrationName for AddRunConcurrencyGroup {
    fn name(&self) -> &str {
        "m20261221_000001_add_run_concurrency_group"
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
impl MigrationTrait for AddRunConcurrencyGroup {
    fn use_transaction(&self) -> Option<bool> {
        Some(false)
    }

    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(COLUMNS_SQL)
            .await?;
        drop_if_invalid(manager).await?;
        concurrently::execute(
            manager,
            &format!("CREATE INDEX CONCURRENTLY IF NOT EXISTS {GROUP_LEASED_INDEX_SQL}"),
        )
        .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        concurrently::execute(
            manager,
            &format!("DROP INDEX CONCURRENTLY IF EXISTS {INDEX}"),
        )
        .await?;
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE agentic_runs \
                 DROP COLUMN IF EXISTS concurrency_max, \
                 DROP COLUMN IF EXISTS concurrency_key",
            )
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The name the migration drops and the name the definition creates are
    /// two literals; a rename of one would leave an `INVALID` leftover in
    /// place, or a `down` that drops nothing.
    #[test]
    fn the_definition_creates_the_index_the_migration_drops() {
        assert!(GROUP_LEASED_INDEX_SQL.starts_with(&format!("{INDEX} ON agentic_runs ")));
    }

    /// The predicate `oxy_airconductor::crud::groups` writes its count to
    /// imply, term by term.
    const GROUP_LEASED_PREDICATE: &str =
        "concurrency_key IS NOT NULL AND parent_run_id IS NULL AND driver_id IS NOT NULL";

    #[test]
    fn the_index_holds_exactly_the_predicate_the_count_implies() {
        assert!(
            GROUP_LEASED_INDEX_SQL.ends_with(&format!("WHERE {GROUP_LEASED_PREDICATE}")),
            "{GROUP_LEASED_INDEX_SQL}"
        );
    }
}
