//! A partial index over the queue's three live statuses.
//!
//! The queue-depth gauges (`oxy_queue_depth_queued`, `_claimed`, `_dead`;
//! oxy-server's `worker_metrics::read_queue_depth`) count
//! `agentic_task_queue` by status and kind, for `queued`, `claimed` and
//! `dead`, on every scrape of every worker. No index covered that predicate:
//! `idx_task_queue_poll` is partial on `queued` alone, `idx_task_queue_reap`
//! on `claimed` alone, nothing held `dead`, and an `IN` list is not split
//! across two partial indexes. So each scrape read the whole table, the
//! `completed` and `cancelled` rows retention keeps for 7 days and the
//! `failed` ones it keeps for 30 included. With this index a scrape reads the
//! live rows only.
//!
//! **Keyed on `queue_status`, and nothing else.** The gauge needs every live
//! row, so the key only has to exist; `queue_status` also lets the dead-letter
//! reads (`queue_status = 'dead'`, which implies the predicate) reach their
//! rows without the table. `spec->>'type'` is deliberately not a key: Postgres
//! does not answer an expression from an index alone, so it would save no heap
//! read, and it would cost a JSONB extraction on every index insert, which a
//! claimed row's heartbeat causes every 15 s.
//!
//! **It duplicates neither partial index.** Poll is ordered by `created_at`
//! for the claim, reap by `last_heartbeat` for the reaper; this one has
//! neither order, so the planner has no reason to prefer it for either.
//!
//! **Frozen DDL, coupled to a query.** A partial index is used only when the
//! query implies its predicate, so the gauge spells the same status list, as
//! literals (a bound parameter proves nothing to the planner once a plan is
//! generic). When they disagree, the fix is a NEW migration, never an edit to
//! this one.
//!
//! **Concurrently, outside a transaction**, unlike the queue's earlier
//! indexes: the table takes a write per claim and per heartbeat, and a plain
//! `CREATE INDEX` blocks them all for the length of the build. A failed
//! concurrent build leaves an `INVALID` index that `IF NOT EXISTS` would skip
//! forever, so a leftover one is dropped first (the shape of the central
//! migrator's `m20261213_000001_function_invocation_created_at_index`). Each
//! `CONCURRENTLY` statement goes through
//! `oxy_migration_tolerance::concurrently::execute`, so the migration
//! session's `lock_timeout` cannot cancel the build while it waits for older
//! transactions to end.
//!
//! **Rollback-safe**: an index the previous deploy ignores, and a ledger row
//! it tolerates (`tolerate_schema_ahead`). The gauge does not depend on it for
//! correctness, only for cost.

use oxy_migration_tolerance::concurrently;
use sea_orm::Statement;
use sea_orm_migration::prelude::*;

const INDEX: &str = "idx_task_queue_live_status";

/// The index's definition. `CONCURRENTLY` is not part of it: the migration
/// adds that, and a test that builds the index inside a transaction cannot.
pub const LIVE_STATUS_INDEX_SQL: &str = "idx_task_queue_live_status \
     ON agentic_task_queue (queue_status) \
     WHERE queue_status IN ('queued', 'claimed', 'dead')";

pub struct AddTaskQueueLiveStatusIndex;

/// Named by hand: `DeriveMigrationName` takes the module path (see
/// `AddCompileTaskBackoffIndex`).
impl MigrationName for AddTaskQueueLiveStatusIndex {
    fn name(&self) -> &str {
        "m20261213_000002_add_task_queue_live_status_index"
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
impl MigrationTrait for AddTaskQueueLiveStatusIndex {
    fn use_transaction(&self) -> Option<bool> {
        Some(false)
    }

    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        drop_if_invalid(manager, INDEX).await?;
        concurrently::execute(
            manager,
            &format!("CREATE INDEX CONCURRENTLY IF NOT EXISTS {LIVE_STATUS_INDEX_SQL}"),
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

    /// The name the migration drops and the name the definition creates are
    /// two literals; a rename of one would leave an `INVALID` leftover in
    /// place, or a `down` that drops nothing.
    #[test]
    fn the_definition_creates_the_index_the_migration_drops() {
        assert!(LIVE_STATUS_INDEX_SQL.starts_with(&format!("{INDEX} ON agentic_task_queue ")));
    }
}
