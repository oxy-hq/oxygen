//! The queue history says why a task failed.
//!
//! `agentic_task_queue_transition_fn` (`queue_operator_tables`) copied
//! `last_error` into a history row's `detail` only when a retry was spent, so
//! a task that ended `failed` left a row saying that it failed and not why.
//! The terminal failure now writes its error to `last_error`
//! (`oxy_airconductor::crud::fail_queue_task_recording`), and this replaces
//! the function so the transition into `failed` carries it too: an execution
//! limit, a refused start, whatever the executor reported.
//!
//! **Only an error this write set.** Two cases, by whether the row's life
//! has spent a retry:
//!
//! - **None spent** (`retry_attempt = 0`): the error on the row is this
//!   write's. Every write that fails a row either records its error or, with
//!   none to record, clears one an earlier life of the task left
//!   (`oxy_airconductor`'s `FORGET_EARLIER_ERROR`; an enqueue does not write
//!   the column). So the value is copied as it is, and a task that fails with
//!   the same words in two lives says why both times.
//! - **Some spent**: the row may still hold the last retried attempt's error,
//!   which a failure that records nothing keeps. `IS DISTINCT FROM
//!   OLD.last_error` keeps that failure from showing the retry's error as its
//!   own. A recorded final failure after retries always differs: its text
//!   names the attempts.
//!
//! **Revert-safe**: the function is replaced in place and reads only columns
//! `AddQueueOperatorTables` made. The previous build writes no `last_error`
//! on a terminal failure and clears none, so under it a task this build
//! failed, re-enqueued and failed again would repeat its earlier error in the
//! history: wrong in that one row, and harmless to everything that runs.

use sea_orm_migration::prelude::*;

use super::queue_operator_tables::TRANSITION_FN_SQL;

/// `TRANSITION_FN_SQL` with one more case for `detail`. Written whole:
/// a migration's DDL is frozen, and the predecessor's text may not change
/// under it.
const TRANSITION_FN_WITH_FAILURE_DETAIL_SQL: &str = "CREATE OR REPLACE FUNCTION agentic_task_queue_transition_fn() \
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
                  CASE \
                      WHEN NEW.retry_attempt > OLD.retry_attempt THEN NEW.last_error \
                      WHEN NEW.queue_status = 'failed' \
                           AND OLD.queue_status IS DISTINCT FROM 'failed' \
                           AND (NEW.retry_attempt = 0 \
                                OR NEW.last_error IS DISTINCT FROM OLD.last_error) \
                          THEN NEW.last_error \
                  END); \
         END IF; \
         RETURN NULL; \
     END; \
     $$ LANGUAGE plpgsql";

pub struct AddQueueFailureDetail;

/// Named by hand: `DeriveMigrationName` takes the module path (see
/// `AddCompileTaskBackoffIndex`).
impl MigrationName for AddQueueFailureDetail {
    fn name(&self) -> &str {
        "m20261221_000001_add_queue_failure_detail"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for AddQueueFailureDetail {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(TRANSITION_FN_WITH_FAILURE_DETAIL_SQL)
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(TRANSITION_FN_SQL)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The replacement changes the `detail` case and nothing else: everything
    /// before it is the predecessor's text.
    #[test]
    fn only_the_detail_case_differs_from_the_function_it_replaces() {
        let (old_head, old_tail) = TRANSITION_FN_SQL
            .split_once("CASE WHEN NEW.retry_attempt > OLD.retry_attempt")
            .expect("the predecessor's detail case");
        assert!(TRANSITION_FN_WITH_FAILURE_DETAIL_SQL.starts_with(old_head));
        assert!(old_tail.starts_with(" THEN NEW.last_error END);"));
        assert!(TRANSITION_FN_WITH_FAILURE_DETAIL_SQL.ends_with("$$ LANGUAGE plpgsql"));
    }
}
