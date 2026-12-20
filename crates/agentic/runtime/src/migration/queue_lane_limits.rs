//! `agentic_queue_lane_limits`, and the index that counts a lane's runs.
//!
//! **The table.** One row per lane an operator has capped
//! (`oxy_airconductor::crud::lanes`): at most `max_in_flight` of the lane's
//! runs in flight across the fleet, and at most
//! `max_in_flight_per_workspace` of those from one workspace. Either may be
//! NULL, and a row with both NULL limits nothing. Empty until someone writes
//! to it, and while it is empty every selection and lease runs as before.
//! `max_in_flight = 0` is allowed and closes the lane; a per-workspace limit
//! of 0 would be the same thing said twice, so it starts at 1.
//!
//! **`idx_agentic_runs_leased_roots (source_type, workspace_id) WHERE` a root
//! holds a driver lease.** A limit is checked by counting the lane's leased
//! root runs, at each selection that finds pending work and again in the
//! lease's own transaction. `agentic_runs` keeps every finished run for its
//! retention window and had no index on the lease, so that count read the
//! table. The predicate holds only runs a driver holds now, which is bounded
//! by the fleet's capacity, not by history. A run enters the index when it is
//! leased and leaves when it ends; the lease heartbeat changes no indexed
//! column, so it stays a heap-only update.
//!
//! **Frozen DDL, coupled to a query**: a partial index is used only when the
//! query implies its predicate, so `crud::lanes::leased_sql` spells
//! `parent_run_id IS NULL AND driver_id IS NOT NULL` as written here.
//!
//! **Concurrently, outside a transaction**, through
//! `oxy_migration_tolerance::concurrently::execute`, a leftover `INVALID`
//! index dropped first (see `task_queue_scaling_indexes`).
//!
//! **Revert-safe**: the previous build reads neither, and with them ignored
//! no lane is limited, which is how it ran before.

use oxy_migration_tolerance::concurrently;
use sea_orm::Statement;
use sea_orm_migration::prelude::*;

const LEASED_ROOTS_INDEX: &str = "idx_agentic_runs_leased_roots";

/// The in-flight count's index. `CONCURRENTLY` is not part of the definition:
/// the migration adds that, and a test that builds it inside a transaction
/// cannot.
pub const LEASED_ROOTS_INDEX_SQL: &str = "idx_agentic_runs_leased_roots \
     ON agentic_runs (source_type, workspace_id) \
     WHERE parent_run_id IS NULL AND driver_id IS NOT NULL";

const LIMITS_TABLE_SQL: &str = "CREATE TABLE IF NOT EXISTS agentic_queue_lane_limits ( \
        lane TEXT PRIMARY KEY, \
        max_in_flight INTEGER CHECK (max_in_flight >= 0), \
        max_in_flight_per_workspace INTEGER CHECK (max_in_flight_per_workspace >= 1), \
        reason TEXT NOT NULL DEFAULT '', \
        updated_by TEXT, \
        updated_at TIMESTAMPTZ NOT NULL DEFAULT now() \
    )";

pub struct AddQueueLaneLimits;

/// Named by hand: `DeriveMigrationName` takes the module path (see
/// `AddCompileTaskBackoffIndex`).
impl MigrationName for AddQueueLaneLimits {
    fn name(&self) -> &str {
        "m20261220_000001_add_queue_lane_limits"
    }
}

async fn drop_if_invalid(manager: &SchemaManager<'_>, index: &str) -> Result<(), DbErr> {
    let db = manager.get_connection();
    let invalid = db
        .query_one_raw(Statement::from_string(
            manager.get_database_backend(),
            format!(
                "SELECT 1 FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid \
                 WHERE c.relname = '{index}' AND pg_table_is_visible(c.oid) \
                   AND NOT i.indisvalid"
            ),
        ))
        .await?;
    if invalid.is_some() {
        concurrently::execute(
            manager,
            &format!("DROP INDEX CONCURRENTLY IF EXISTS {index}"),
        )
        .await?;
    }
    Ok(())
}

#[async_trait::async_trait]
impl MigrationTrait for AddQueueLaneLimits {
    fn use_transaction(&self) -> Option<bool> {
        Some(false)
    }

    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(LIMITS_TABLE_SQL)
            .await?;
        drop_if_invalid(manager, LEASED_ROOTS_INDEX).await?;
        concurrently::execute(
            manager,
            &format!("CREATE INDEX CONCURRENTLY IF NOT EXISTS {LEASED_ROOTS_INDEX_SQL}"),
        )
        .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        concurrently::execute(
            manager,
            &format!("DROP INDEX CONCURRENTLY IF EXISTS {LEASED_ROOTS_INDEX}"),
        )
        .await?;
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE IF EXISTS agentic_queue_lane_limits")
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
        assert!(
            LEASED_ROOTS_INDEX_SQL.starts_with(&format!("{LEASED_ROOTS_INDEX} ON agentic_runs "))
        );
    }
}
