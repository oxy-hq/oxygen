//! `agentic_task_queue.dedupe_key`, and the partial unique index that makes it
//! a promise: at most one **live** (`queued` or `claimed`) task per key
//! (gap G10, `internal-docs/2026-12-13-reference-architecture-review.md`).
//!
//! The queue's keyed enqueue (`oxy_airconductor::crud::enqueue::enqueue_task_once`)
//! inserts with `ON CONFLICT DO NOTHING`, and this index is the conflict, so
//! two replicas enqueueing the same key at once queue one task: the second
//! insert waits on the first's uncommitted row and then does nothing. A
//! read-then-write check could not hold that.
//!
//! **Live rows only.** A task that ends (`completed`, `failed`, `cancelled`,
//! `dead`) leaves the index and frees its key; why is on
//! `agentic_core::task_queue::DedupeKey`. The row keeps the key, so a finished
//! task still says what it was deduped on.
//!
//! **Frozen DDL, coupled to a query.** The joined-task lookup in the queue
//! spells the same predicate, as literals, so the planner can use this index
//! for it. When they disagree, the fix is a NEW migration, never an edit here.
//!
//! **Revert-safe** (`internal-docs/revert-safe-migrations.md`): a nullable
//! column with no default, which the previous binary neither reads nor writes
//! (its inserts leave it NULL, and NULL is outside the index), and a ledger row
//! it tolerates (`tolerate_schema_ahead`). Adding a nullable column with no
//! default rewrites nothing; it takes the table's lock for an instant, inside
//! the migration session's `lock_timeout`.
//!
//! **Concurrently, outside a transaction**, as
//! `AddTaskQueueLiveStatusIndex`: the table takes a write per claim and per
//! heartbeat, and a plain `CREATE INDEX` blocks them all for the build. A
//! failed concurrent build leaves an `INVALID` index that `IF NOT EXISTS` would
//! skip forever, so a leftover one is dropped first. No existing row has a key,
//! so the unique build cannot fail on a duplicate.

use oxy_migration_tolerance::concurrently;
use sea_orm::Statement;
use sea_orm_migration::prelude::*;

const INDEX: &str = "idx_task_queue_dedupe_key_live";

/// The index's definition. `CONCURRENTLY` is not part of it: the migration
/// adds that, and a test that builds the index inside a transaction cannot.
pub const DEDUPE_KEY_INDEX_SQL: &str = "idx_task_queue_dedupe_key_live \
     ON agentic_task_queue (dedupe_key) \
     WHERE dedupe_key IS NOT NULL AND queue_status IN ('queued', 'claimed')";

pub struct AddTaskQueueDedupeKey;

/// Named by hand: `DeriveMigrationName` takes the module path (see
/// `AddCompileTaskBackoffIndex`).
impl MigrationName for AddTaskQueueDedupeKey {
    fn name(&self) -> &str {
        "m20261216_000001_add_task_queue_dedupe_key"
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
impl MigrationTrait for AddTaskQueueDedupeKey {
    fn use_transaction(&self) -> Option<bool> {
        Some(false)
    }

    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE agentic_task_queue ADD COLUMN IF NOT EXISTS dedupe_key TEXT",
            )
            .await?;
        drop_if_invalid(manager, INDEX).await?;
        concurrently::execute(
            manager,
            &format!("CREATE UNIQUE INDEX CONCURRENTLY IF NOT EXISTS {DEDUPE_KEY_INDEX_SQL}"),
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
            .execute_unprepared("ALTER TABLE agentic_task_queue DROP COLUMN IF EXISTS dedupe_key")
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
        assert!(DEDUPE_KEY_INDEX_SQL.starts_with(&format!("{INDEX} ON agentic_task_queue ")));
    }

    /// The key is unique over the live statuses, and over nothing else: a
    /// terminal status in the predicate would hold a finished task's key.
    #[test]
    fn the_index_holds_live_rows_only() {
        use agentic_core::task_queue::QueueStatus;
        for status in QueueStatus::ALL {
            let listed = DEDUPE_KEY_INDEX_SQL.contains(&format!("'{}'", status.as_str()));
            assert_eq!(listed, status.is_live(), "{status:?}");
        }
    }
}
