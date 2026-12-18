//! [`DurableTaskQueue`], the queue's adapter of the kernel `TaskQueue` and
//! `TaskStore` ports (domain AC1c), over `agentic_task_queue` and
//! `agentic_task_outcomes`.
//!
//! A thin delegation to the queue's crud, never new SQL, so a row written
//! through a port is the row the direct call writes
//! (`tests/integration/task_queue_port_test.rs` pins it both ways). Stateless:
//! the handle comes with each call, a connection or the caller's transaction,
//! so one value serves both and the composition hands it on as a required
//! port. Statuses cross as kernel enums and are stored as the same strings as
//! before.

use agentic_core::airconductor::{TaskScope, TerminalWrite};
use agentic_core::task_queue::{
    ChildOutcome, DedupeKey, Enqueued, MAX_DEDUPE_KEY_LEN, NewTask, OutcomeRecord, OutcomeStatus,
    OwnedTerminal, QueueEntry, QueueError, QueueStatus, TaskQueue, TaskStore,
};
use sea_orm::{ConnectionTrait, DbErr};

use super::crud::{enqueue, outcomes, queue};
use super::entity::{task_outcome, task_queue};

/// The queue over Postgres.
#[derive(Debug, Clone, Copy, Default)]
pub struct DurableTaskQueue;

fn fail(task_id: &str) -> impl FnOnce(DbErr) -> QueueError + '_ {
    move |e| QueueError::new(task_id, e)
}

/// A stored status no kernel enum names: the row was written by something
/// that is not this queue's code.
fn unknown(task_id: &str, column: &str, stored: &str) -> QueueError {
    QueueError::new(task_id, format!("unknown {column} {stored:?}"))
}

/// The scope a row's `scope_owned` flag records, the inverse of
/// [`TaskScope::is_owned`].
fn scope_of(scope_owned: bool) -> TaskScope {
    if scope_owned {
        TaskScope::Scoped
    } else {
        TaskScope::Global
    }
}

/// A key the queue refuses before writing: one built for another kind (it
/// would share that kind's namespace), or one past the length cap.
fn check_key(task: &NewTask<'_>, key: &DedupeKey) -> Result<(), QueueError> {
    if !key.belongs_to(task.spec) {
        return Err(QueueError::new(
            task.task_id,
            format!("dedupe key {:?} was built for another kind", key.as_str()),
        ));
    }
    if key.as_str().len() > MAX_DEDUPE_KEY_LEN {
        return Err(QueueError::new(
            task.task_id,
            format!("dedupe key longer than {MAX_DEDUPE_KEY_LEN} bytes"),
        ));
    }
    Ok(())
}

fn queue_entry(row: task_queue::Model) -> Result<QueueEntry, QueueError> {
    let status = QueueStatus::parse(&row.queue_status)
        .ok_or_else(|| unknown(&row.task_id, "queue_status", &row.queue_status))?;
    Ok(QueueEntry {
        status,
        scope: scope_of(row.scope_owned),
        claim_count: row.claim_count,
        task_id: row.task_id,
        run_id: row.run_id,
        parent_task_id: row.parent_task_id,
        worker_id: row.worker_id,
    })
}

fn outcome_record(row: task_outcome::Model) -> Result<OutcomeRecord, QueueError> {
    let status = OutcomeStatus::parse(&row.status)
        .ok_or_else(|| unknown(&row.child_id, "outcome status", &row.status))?;
    Ok(OutcomeRecord {
        status,
        child_id: row.child_id,
        parent_id: row.parent_id,
        answer: row.answer,
    })
}

#[async_trait::async_trait]
impl<C: ConnectionTrait + Sync> TaskQueue<C> for DurableTaskQueue {
    async fn enqueue(&self, db: &C, task: NewTask<'_>) -> Result<(), QueueError> {
        let NewTask {
            task_id,
            run_id,
            parent_task_id,
            spec,
            policy,
            scope,
            available_at,
        } = task;
        let write = match available_at {
            None => {
                queue::enqueue_task(db, task_id, run_id, parent_task_id, spec, policy, scope).await
            }
            Some(at) => {
                queue::enqueue_task_at(db, task_id, run_id, parent_task_id, spec, policy, scope, at)
                    .await
            }
        };
        write.map_err(fail(task_id))
    }

    async fn enqueue_once(
        &self,
        db: &C,
        task: NewTask<'_>,
        key: &DedupeKey,
    ) -> Result<Enqueued, QueueError> {
        check_key(&task, key)?;
        let write = enqueue::enqueue_task_once(db, &task, key.as_str())
            .await
            .map_err(fail(task.task_id))?;
        Ok(match write {
            enqueue::KeyedEnqueue::Inserted => Enqueued::Queued,
            enqueue::KeyedEnqueue::Held { task_id, run_id } => Enqueued::Joined { task_id, run_id },
        })
    }

    async fn count_live_under(&self, db: &C, scope: &DedupeKey) -> Result<u64, QueueError> {
        let prefix = scope.child_prefix();
        enqueue::count_live_under(db, &prefix)
            .await
            .map_err(fail(scope.as_str()))
    }

    async fn entry(&self, db: &C, task_id: &str) -> Result<Option<QueueEntry>, QueueError> {
        let row = queue::get_queue_entry(db, task_id)
            .await
            .map_err(fail(task_id))?;
        row.map(queue_entry).transpose()
    }

    async fn cancel_for_run(&self, db: &C, run_id: &str) -> Result<u64, QueueError> {
        queue::cancel_queued_tasks_for_run(db, run_id)
            .await
            .map_err(fail(run_id))
    }
}

#[async_trait::async_trait]
impl<C: ConnectionTrait + Sync> TaskStore<C> for DurableTaskQueue {
    async fn set_terminal_status_owned(
        &self,
        db: &C,
        write: OwnedTerminal<'_>,
    ) -> Result<TerminalWrite, QueueError> {
        queue::set_terminal_status_owned(
            db,
            write.task_id,
            write.worker_id,
            write.claim_epoch,
            write.status.as_str(),
        )
        .await
        .map_err(fail(write.task_id))
    }

    async fn fail_orphaned_claim(&self, db: &C, task_id: &str) -> Result<u64, QueueError> {
        queue::fail_orphaned_claim(db, task_id)
            .await
            .map_err(fail(task_id))
    }

    async fn outcomes_for_parent(
        &self,
        db: &C,
        parent_task_id: &str,
    ) -> Result<Vec<OutcomeRecord>, QueueError> {
        let rows = outcomes::get_outcomes_for_parent(db, parent_task_id)
            .await
            .map_err(fail(parent_task_id))?;
        // A row whose status is none of the four is skipped with the warning
        // the coordinator's recovery logged for it before this read went
        // through the port, not failed: the parent's other children still
        // count, and that child stays live (domain AC1e-0b).
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                if OutcomeStatus::parse(&row.status).is_none() {
                    tracing::warn!(
                        target: "coordinator",
                        parent_id = parent_task_id,
                        child_id = %row.child_id,
                        status = %row.status,
                        "outcome with a non-terminal status ignored; child stays live"
                    );
                    return None;
                }
                outcome_record(row).ok()
            })
            .collect())
    }

    async fn record_outcome(&self, db: &C, outcome: ChildOutcome<'_>) -> Result<(), QueueError> {
        outcomes::insert_task_outcome(
            db,
            outcome.child_task_id,
            outcome.parent_task_id,
            outcome.status.as_str(),
            outcome.answer,
        )
        .await
        .map_err(fail(outcome.child_task_id))
    }

    async fn set_status_unowned(
        &self,
        db: &C,
        task_id: &str,
        status: QueueStatus,
    ) -> Result<(), QueueError> {
        queue::set_queue_status_unowned(db, task_id, status.as_str())
            .await
            .map_err(fail(task_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom(kind: &str) -> agentic_core::delegation::TaskSpec {
        agentic_core::delegation::TaskSpec::Custom {
            kind: kind.into(),
            payload: serde_json::Value::Null,
        }
    }

    fn task(spec: &agentic_core::delegation::TaskSpec) -> NewTask<'_> {
        NewTask {
            task_id: "t",
            run_id: "t",
            parent_task_id: None,
            spec,
            policy: None,
            scope: TaskScope::Global,
            available_at: None,
        }
    }

    /// A key built for the task's own kind passes; one built for another kind
    /// is refused before anything is written.
    #[test]
    fn a_key_for_another_kind_is_refused() {
        let spec = custom("react_memory_merge");
        let own = DedupeKey::for_spec(&spec, &["ws", "user"]);
        assert!(check_key(&task(&spec), &own).is_ok());
        let other = DedupeKey::for_spec(&custom("quiet_summary"), &["ws", "user"]);
        let err = check_key(&task(&spec), &other).unwrap_err();
        assert!(err.to_string().contains("another kind"), "{err}");
    }

    /// The cap is on the stored key, the namespace included.
    #[test]
    fn a_key_past_the_cap_is_refused() {
        let spec = custom("k");
        let prefix = "custom/k:".len();
        let at_cap = "x".repeat(MAX_DEDUPE_KEY_LEN - prefix);
        assert!(check_key(&task(&spec), &DedupeKey::for_spec(&spec, &[&at_cap])).is_ok());
        let over = format!("{at_cap}x");
        let err = check_key(&task(&spec), &DedupeKey::for_spec(&spec, &[&over])).unwrap_err();
        assert!(err.to_string().contains("longer than"), "{err}");
    }

    /// `scope_owned` and the kernel's scope map to each other both ways.
    #[test]
    fn scope_owned_maps_to_the_scope_and_back() {
        for scope in [TaskScope::Scoped, TaskScope::Global] {
            assert_eq!(scope_of(scope.is_owned()), scope);
        }
        assert_eq!(scope_of(true), TaskScope::Scoped);
        assert_eq!(scope_of(false), TaskScope::Global);
        assert!(scope_of(true).is_owned());
        assert!(!scope_of(false).is_owned());
    }
}
