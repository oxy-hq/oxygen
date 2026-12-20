//! Two partial indexes for the queue's per-task statements, and a vacuum
//! setting for its churn. Each removes a cost that grew with the table rather
//! than with the work in hand (`internal-docs/worker-fleet.md`, "Scaling the
//! queue").
//!
//! **`idx_task_queue_root_queued (root_task_id, created_at) WHERE queued`.**
//! Every claim is scoped to one run's tree (`claim_task_under_root`:
//! `root_task_id = $2`, `queued`, oldest first, `LIMIT 1`). The planner had
//! two indexes to choose from and neither fit: `idx_task_queue_root_task_id`
//! reads the whole tree, finished rows included (retention keeps them 7 to 30
//! days), and sorts it; `idx_task_queue_poll` reads every tenant's queued
//! rows in order until one belongs to this root. So draining a wide fan-out
//! cost the square of its size, and a backlog made every claim slower for
//! everyone. With this index a claim is one descent to the oldest queued row
//! of its own tree. The run selections (`find_pending_global_runs`, every
//! second on every node; `find_stuck_runs`) join the queue on the same
//! `root_task_id` and `queued`, so they read it too.
//!
//! **`idx_task_queue_terminal_updated (updated_at) WHERE` a terminal
//! status.** Retention (`purge_old_terminal_tasks`) deletes terminal rows past
//! their window, hourly, from every process. No index held `updated_at` for
//! them, so each pass read the table. The pass is batched now, which without
//! this index would be one table read per batch.
//!
//! **Neither costs the heartbeat anything.** A `claimed` row is in neither
//! predicate, so the 15 s heartbeat inserts into neither. A row enters the
//! first when it is queued and leaves at its claim; it enters the second once,
//! when it ends.
//!
//! **Frozen DDL, coupled to queries**, like `idx_task_queue_live_status`: a
//! partial index is used only when the query implies its predicate, so the
//! claim and the purge spell their statuses as literals. When they disagree,
//! the fix is a new migration.
//!
//! **Autovacuum at 5% dead rows, analyze at 2%.** A task's life is an insert
//! and at least three updates, plus one per heartbeat, none of them heap-only
//! (each changes an indexed column). At the default 20% the table carries a
//! fifth of itself in dead rows before a vacuum starts, and the statistics the
//! planner chooses between these indexes with go stale the same way.
//! `adr-postgres-as-worker-queue.md` asked for this from the start and no
//! migration had set it. The cost limit is left to the instance: RDS sizes it
//! from memory, and a fixed number here could lower it.
//!
//! **Concurrently, outside a transaction**, each build through
//! `oxy_migration_tolerance::concurrently::execute`, a leftover `INVALID`
//! index dropped first (see `task_queue_live_status_index`). The storage
//! parameters need only `SHARE UPDATE EXCLUSIVE`, which blocks no read or
//! write, and run under the session's `lock_timeout`.
//!
//! **Rollback-safe**: two indexes and two settings the previous deploy
//! ignores. Nothing depends on them for correctness, only for cost.

use oxy_migration_tolerance::concurrently;
use sea_orm::Statement;
use sea_orm_migration::prelude::*;

const ROOT_QUEUED_INDEX: &str = "idx_task_queue_root_queued";
const TERMINAL_UPDATED_INDEX: &str = "idx_task_queue_terminal_updated";

/// The claim's index. `CONCURRENTLY` is not part of the definition: the
/// migration adds that, and a test that builds it inside a transaction cannot.
pub const ROOT_QUEUED_INDEX_SQL: &str = "idx_task_queue_root_queued \
     ON agentic_task_queue (root_task_id, created_at) \
     WHERE queue_status = 'queued'";

/// Retention's index.
pub const TERMINAL_UPDATED_INDEX_SQL: &str = "idx_task_queue_terminal_updated \
     ON agentic_task_queue (updated_at) \
     WHERE queue_status IN ('completed', 'cancelled', 'failed', 'dead')";

const AUTOVACUUM_SQL: &str = "ALTER TABLE agentic_task_queue SET ( \
     autovacuum_vacuum_scale_factor = 0.05, \
     autovacuum_analyze_scale_factor = 0.02)";

pub struct AddTaskQueueScalingIndexes;

/// Named by hand: `DeriveMigrationName` takes the module path (see
/// `AddCompileTaskBackoffIndex`).
impl MigrationName for AddTaskQueueScalingIndexes {
    fn name(&self) -> &str {
        "m20261219_000003_add_task_queue_scaling_indexes"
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

async fn build(manager: &SchemaManager<'_>, index: &str, definition: &str) -> Result<(), DbErr> {
    drop_if_invalid(manager, index).await?;
    concurrently::execute(
        manager,
        &format!("CREATE INDEX CONCURRENTLY IF NOT EXISTS {definition}"),
    )
    .await
}

#[async_trait::async_trait]
impl MigrationTrait for AddTaskQueueScalingIndexes {
    fn use_transaction(&self) -> Option<bool> {
        Some(false)
    }

    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(AUTOVACUUM_SQL)
            .await?;
        build(manager, ROOT_QUEUED_INDEX, ROOT_QUEUED_INDEX_SQL).await?;
        build(manager, TERMINAL_UPDATED_INDEX, TERMINAL_UPDATED_INDEX_SQL).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for index in [TERMINAL_UPDATED_INDEX, ROOT_QUEUED_INDEX] {
            concurrently::execute(
                manager,
                &format!("DROP INDEX CONCURRENTLY IF EXISTS {index}"),
            )
            .await?;
        }
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE agentic_task_queue RESET ( \
                 autovacuum_vacuum_scale_factor, autovacuum_analyze_scale_factor)",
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
    fn each_definition_creates_the_index_the_migration_drops() {
        for (index, definition) in [
            (ROOT_QUEUED_INDEX, ROOT_QUEUED_INDEX_SQL),
            (TERMINAL_UPDATED_INDEX, TERMINAL_UPDATED_INDEX_SQL),
        ] {
            assert!(definition.starts_with(&format!("{index} ON agentic_task_queue ")));
        }
    }
}
