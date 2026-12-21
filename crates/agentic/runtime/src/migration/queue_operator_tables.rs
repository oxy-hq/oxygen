//! What an operator needs to run the task queue, not only read it: a task's
//! history, the workers that exist, and a pause.
//!
//! Four additions, one migration, because the staff console reads them
//! together and none is useful to a build that lacks the others.
//!
//! - **`agentic_task_transitions`**: one row per change of a queue row's
//!   status, claim or retry attempt, written by a trigger on
//!   `agentic_task_queue`. A trigger, not a write beside each status change in
//!   Rust: the queue has a dozen doors into a status (claim, adopt, complete,
//!   fail, cancel, defer, release, reap, dead-letter, retry, re-enqueue, the
//!   staff retry), each fenced and tested, and a history that one of them
//!   forgot would be worse than none. The `WHEN` clause keeps a heartbeat (the
//!   most frequent write by far) from calling the function at all.
//! - **`agentic_task_queue.last_error`**: the error of the attempt a retry
//!   replaced. Until now it was a log line: the row went back to `queued` and
//!   kept nothing. The trigger copies it into the transition as `detail`.
//! - **`agentic_workers`**: the processes that drive queue work, by heartbeat.
//!   The console could only infer a worker from the rows it had claimed, so an
//!   idle fleet looked like no fleet, and a dead worker like a quiet one.
//! - **`agentic_queue_pauses`**: an operator's "start nothing new", for the
//!   whole queue, one run kind or one workspace, read by the two run
//!   selections (`oxy_airconductor::crud::recovery`). A row is the pause;
//!   deleting it, or its `expires_at` passing, lifts it.
//!
//! **The trigger function cannot fail a queue write on its own account.** It
//! is one INSERT of values computed from the row, into a table whose only
//! constraint is the foreign key to the row being written. No lookup, no
//! cast of stored text, and no `EXCEPTION` block (which would open a
//! subtransaction on every claim). The foreign key cascades both ways for
//! the same reason: with `ON DELETE` alone, a statement that rewrites a
//! `task_id` (a test backdating a keyed task does) was refused once the
//! task had a history.
//!
//! **Revert-safe**: the previous build reads and writes none of this. The
//! trigger keeps recording under it, and the retention sweep it lacks is
//! covered by the cascade from `agentic_task_queue`, whose terminal rows that
//! build still prunes.

use sea_orm_migration::prelude::*;

use super::column_exists;

pub struct AddQueueOperatorTables;

/// Named by hand: `DeriveMigrationName` takes the module path (see
/// `AddCompileTaskBackoffIndex`).
impl MigrationName for AddQueueOperatorTables {
    fn name(&self) -> &str {
        "m20261219_000002_add_queue_operator_tables"
    }
}

/// The changes worth a history row. A heartbeat changes none of them.
pub const TRANSITION_WHEN_SQL: &str = "OLD.queue_status IS DISTINCT FROM NEW.queue_status \
     OR OLD.claim_epoch IS DISTINCT FROM NEW.claim_epoch \
     OR OLD.retry_attempt IS DISTINCT FROM NEW.retry_attempt";

const TRANSITIONS_TABLE_SQL: &str = "CREATE TABLE IF NOT EXISTS agentic_task_transitions ( \
        id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY, \
        task_id TEXT NOT NULL REFERENCES agentic_task_queue(task_id) \
            ON DELETE CASCADE ON UPDATE CASCADE, \
        run_id TEXT NOT NULL, \
        at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(), \
        from_status TEXT, \
        to_status TEXT NOT NULL, \
        worker_id TEXT, \
        claim_epoch BIGINT NOT NULL, \
        claim_count INTEGER NOT NULL, \
        retry_attempt INTEGER NOT NULL, \
        available_at TIMESTAMPTZ, \
        elapsed_ms BIGINT, \
        detail TEXT \
    )";

const WORKERS_TABLE_SQL: &str = "CREATE TABLE IF NOT EXISTS agentic_workers ( \
        worker_id TEXT PRIMARY KEY, \
        role TEXT NOT NULL, \
        host TEXT NOT NULL, \
        version TEXT NOT NULL, \
        commit_sha TEXT, \
        max_inflight INTEGER NOT NULL, \
        started_at TIMESTAMPTZ NOT NULL, \
        last_seen_at TIMESTAMPTZ NOT NULL, \
        stopped_at TIMESTAMPTZ \
    )";

const PAUSES_TABLE_SQL: &str = "CREATE TABLE IF NOT EXISTS agentic_queue_pauses ( \
        id UUID PRIMARY KEY, \
        scope TEXT NOT NULL CHECK (scope IN ('all', 'source_type', 'workspace')), \
        target TEXT NOT NULL DEFAULT '', \
        reason TEXT NOT NULL, \
        paused_by TEXT NOT NULL, \
        paused_at TIMESTAMPTZ NOT NULL DEFAULT now(), \
        expires_at TIMESTAMPTZ, \
        UNIQUE (scope, target) \
    )";

/// `elapsed_ms`: how long the state just left lasted. Leaving `queued` for a
/// claim, since the row became claimable (its last write or its
/// `available_at`, whichever is later): the wait. Leaving `claimed`, since the
/// claim: the execution, or the time a dead worker held it.
pub(super) const TRANSITION_FN_SQL: &str = "CREATE OR REPLACE FUNCTION agentic_task_queue_transition_fn() \
     RETURNS TRIGGER AS $$ \
     BEGIN \
         IF TG_OP = 'INSERT' THEN \
             INSERT INTO agentic_task_transitions \
                 (task_id, run_id, from_status, to_status, worker_id, claim_epoch, \
                  claim_count, retry_attempt, available_at) \
             VALUES \
                 (NEW.task_id, NEW.run_id, NULL, NEW.queue_status, NEW.worker_id, \
                  NEW.claim_epoch, NEW.claim_count, NEW.retry_attempt, NEW.available_at); \
         ELSE \
             INSERT INTO agentic_task_transitions \
                 (task_id, run_id, from_status, to_status, worker_id, claim_epoch, \
                  claim_count, retry_attempt, available_at, elapsed_ms, detail) \
             VALUES \
                 (NEW.task_id, NEW.run_id, OLD.queue_status, NEW.queue_status, \
                  COALESCE(NEW.worker_id, OLD.worker_id), NEW.claim_epoch, \
                  NEW.claim_count, NEW.retry_attempt, NEW.available_at, \
                  CASE \
                      WHEN OLD.queue_status = 'queued' AND NEW.queue_status = 'claimed' THEN \
                          GREATEST(0, (EXTRACT(EPOCH FROM clock_timestamp() \
                              - GREATEST(OLD.updated_at, OLD.available_at)) * 1000)::bigint) \
                      WHEN OLD.queue_status = 'claimed' AND OLD.claimed_at IS NOT NULL THEN \
                          GREATEST(0, (EXTRACT(EPOCH FROM clock_timestamp() \
                              - OLD.claimed_at) * 1000)::bigint) \
                  END, \
                  CASE WHEN NEW.retry_attempt > OLD.retry_attempt THEN NEW.last_error END); \
         END IF; \
         RETURN NULL; \
     END; \
     $$ LANGUAGE plpgsql";

#[async_trait::async_trait]
impl MigrationTrait for AddQueueOperatorTables {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        if !column_exists(manager, "agentic_task_queue", "last_error").await? {
            db.execute_unprepared("ALTER TABLE agentic_task_queue ADD COLUMN last_error TEXT")
                .await?;
        }
        for sql in [
            TRANSITIONS_TABLE_SQL,
            // The console reads one task's history in order, and the cascade
            // from the queue row deletes by `task_id`.
            "CREATE INDEX IF NOT EXISTS idx_task_transitions_task \
             ON agentic_task_transitions (task_id, id)",
            // The latency read and the age prune both range over `at`.
            "CREATE INDEX IF NOT EXISTS idx_task_transitions_at \
             ON agentic_task_transitions (at)",
            WORKERS_TABLE_SQL,
            PAUSES_TABLE_SQL,
            TRANSITION_FN_SQL,
            "DROP TRIGGER IF EXISTS agentic_task_queue_transition_insert_trigger \
             ON agentic_task_queue",
            "CREATE TRIGGER agentic_task_queue_transition_insert_trigger \
             AFTER INSERT ON agentic_task_queue \
             FOR EACH ROW EXECUTE FUNCTION agentic_task_queue_transition_fn()",
            "DROP TRIGGER IF EXISTS agentic_task_queue_transition_update_trigger \
             ON agentic_task_queue",
        ] {
            db.execute_unprepared(sql).await?;
        }
        db.execute_unprepared(&format!(
            "CREATE TRIGGER agentic_task_queue_transition_update_trigger \
             AFTER UPDATE ON agentic_task_queue \
             FOR EACH ROW WHEN ({TRANSITION_WHEN_SQL}) \
             EXECUTE FUNCTION agentic_task_queue_transition_fn()"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for sql in [
            "DROP TRIGGER IF EXISTS agentic_task_queue_transition_update_trigger \
             ON agentic_task_queue",
            "DROP TRIGGER IF EXISTS agentic_task_queue_transition_insert_trigger \
             ON agentic_task_queue",
            "DROP FUNCTION IF EXISTS agentic_task_queue_transition_fn()",
            "DROP TABLE IF EXISTS agentic_task_transitions",
            "DROP TABLE IF EXISTS agentic_queue_pauses",
            "DROP TABLE IF EXISTS agentic_workers",
        ] {
            db.execute_unprepared(sql).await?;
        }
        if column_exists(manager, "agentic_task_queue", "last_error").await? {
            db.execute_unprepared("ALTER TABLE agentic_task_queue DROP COLUMN last_error")
                .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The function reads `NEW.last_error`, so the column has to exist before
    /// the function first runs: `up` adds it first.
    #[test]
    fn the_function_names_only_columns_the_migration_or_its_predecessors_made() {
        for column in ["last_error", "claim_epoch", "retry_attempt", "available_at"] {
            assert!(
                TRANSITION_FN_SQL.contains(&format!("NEW.{column}")),
                "{column}"
            );
        }
    }

    /// A heartbeat writes `last_heartbeat` and `updated_at` only; were either
    /// in the predicate, every beat of every claim would write a history row.
    #[test]
    fn a_heartbeat_is_not_a_transition() {
        for column in ["last_heartbeat", "updated_at", "worker_id"] {
            assert!(!TRANSITION_WHEN_SQL.contains(column), "{column}");
        }
    }
}
