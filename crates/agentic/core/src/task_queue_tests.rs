//! The statuses map to exactly the strings stored today, and the ports are
//! usable as trait objects over any handle.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::*;

/// The stored strings, pinned: a rename here would change what is on disk.
#[test]
fn every_status_maps_to_its_stored_string_and_back() {
    let queue = [
        (QueueStatus::Queued, "queued"),
        (QueueStatus::Claimed, "claimed"),
        (QueueStatus::Completed, "completed"),
        (QueueStatus::Failed, "failed"),
        (QueueStatus::Cancelled, "cancelled"),
        (QueueStatus::Dead, "dead"),
    ];
    assert_eq!(queue.len(), QueueStatus::ALL.len());
    for (status, stored) in queue {
        assert_eq!(status.as_str(), stored);
        assert_eq!(QueueStatus::parse(stored), Some(status));
    }
    let outcome = [
        (OutcomeStatus::Done, "done"),
        (OutcomeStatus::Failed, "failed"),
        (OutcomeStatus::Cancelled, "cancelled"),
        (OutcomeStatus::TimedOut, "timed_out"),
    ];
    assert_eq!(outcome.len(), OutcomeStatus::ALL.len());
    for (status, stored) in outcome {
        assert_eq!(status.as_str(), stored);
        assert_eq!(OutcomeStatus::parse(stored), Some(status));
    }
    assert_eq!(QueueStatus::parse("running"), None);
    assert_eq!(OutcomeStatus::parse("completed"), None);
}

#[test]
fn only_queued_and_claimed_are_live() {
    let live: Vec<_> = QueueStatus::ALL
        .into_iter()
        .filter(|s| s.is_live())
        .collect();
    assert_eq!(live, [QueueStatus::Queued, QueueStatus::Claimed]);
}

/// A queue over an in-memory map: the handle is the map.
#[derive(Default)]
struct Rows {
    tasks: Mutex<HashMap<String, QueueEntry>>,
    outcomes: Mutex<HashMap<String, OutcomeRecord>>,
}

struct InMemory;

#[async_trait::async_trait]
impl TaskQueue<Rows> for InMemory {
    async fn enqueue(&self, db: &Rows, task: NewTask<'_>) -> Result<(), QueueError> {
        db.tasks.lock().unwrap().insert(
            task.task_id.to_string(),
            QueueEntry {
                task_id: task.task_id.to_string(),
                run_id: task.run_id.to_string(),
                parent_task_id: task.parent_task_id.map(ToString::to_string),
                status: QueueStatus::Queued,
                worker_id: None,
                scope: task.scope,
                claim_count: 0,
            },
        );
        Ok(())
    }

    async fn entry(&self, db: &Rows, task_id: &str) -> Result<Option<QueueEntry>, QueueError> {
        Ok(db.tasks.lock().unwrap().get(task_id).cloned())
    }

    async fn cancel_for_run(&self, db: &Rows, run_id: &str) -> Result<u64, QueueError> {
        let mut n = 0;
        for row in db.tasks.lock().unwrap().values_mut() {
            if row.run_id == run_id && row.status.is_live() {
                row.status = QueueStatus::Cancelled;
                n += 1;
            }
        }
        Ok(n)
    }
}

#[async_trait::async_trait]
impl TaskStore<Rows> for InMemory {
    async fn set_terminal_status_owned(
        &self,
        db: &Rows,
        write: OwnedTerminal<'_>,
    ) -> Result<TerminalWrite, QueueError> {
        let mut tasks = db.tasks.lock().unwrap();
        let Some(row) = tasks.get_mut(write.task_id) else {
            return Ok(TerminalWrite::NoRow);
        };
        if row.worker_id.as_deref() != Some(write.worker_id) {
            return Ok(TerminalWrite::NotOwned);
        }
        row.status = write.status;
        Ok(TerminalWrite::Stamped)
    }

    async fn fail_orphaned_claim(&self, _db: &Rows, _task_id: &str) -> Result<u64, QueueError> {
        Ok(0)
    }

    async fn outcomes_for_parent(
        &self,
        db: &Rows,
        parent_task_id: &str,
    ) -> Result<Vec<OutcomeRecord>, QueueError> {
        Ok(db
            .outcomes
            .lock()
            .unwrap()
            .values()
            .filter(|o| o.parent_id == parent_task_id)
            .cloned()
            .collect())
    }

    async fn record_outcome(&self, db: &Rows, outcome: ChildOutcome<'_>) -> Result<(), QueueError> {
        db.outcomes.lock().unwrap().insert(
            outcome.child_task_id.to_string(),
            OutcomeRecord {
                child_id: outcome.child_task_id.to_string(),
                parent_id: outcome.parent_task_id.to_string(),
                status: outcome.status,
                answer: outcome.answer.map(ToString::to_string),
            },
        );
        Ok(())
    }

    async fn set_status_unowned(
        &self,
        db: &Rows,
        task_id: &str,
        status: QueueStatus,
    ) -> Result<(), QueueError> {
        if let Some(row) = db.tasks.lock().unwrap().get_mut(task_id) {
            row.status = status;
        }
        Ok(())
    }
}

fn spec() -> TaskSpec {
    TaskSpec::Custom {
        kind: "k".into(),
        payload: serde_json::Value::Null,
    }
}

#[tokio::test]
async fn a_task_is_queued_read_back_and_cancelled_through_the_trait_object() {
    let queue: Arc<dyn TaskQueue<Rows>> = Arc::new(InMemory);
    let db = Rows::default();
    let spec = spec();
    queue
        .enqueue(
            &db,
            NewTask {
                task_id: "r",
                run_id: "r",
                parent_task_id: None,
                spec: &spec,
                policy: None,
                scope: TaskScope::Global,
                available_at: None,
            },
        )
        .await
        .unwrap();
    let entry = queue.entry(&db, "r").await.unwrap().expect("queued");
    assert_eq!(entry.status, QueueStatus::Queued);
    assert_eq!(entry.scope, TaskScope::Global);
    assert_eq!(queue.cancel_for_run(&db, "r").await.unwrap(), 1);
    assert_eq!(
        queue.entry(&db, "r").await.unwrap().unwrap().status,
        QueueStatus::Cancelled
    );
    assert!(queue.entry(&db, "gone").await.unwrap().is_none());
}

#[tokio::test]
async fn an_outcome_is_recorded_once_and_read_back_for_its_parent() {
    let store: Arc<dyn TaskStore<Rows>> = Arc::new(InMemory);
    let db = Rows::default();
    let outcome = ChildOutcome {
        child_task_id: "r.1",
        parent_task_id: "r",
        status: OutcomeStatus::Done,
        answer: Some("42"),
    };
    store.record_outcome(&db, outcome).await.unwrap();
    store.record_outcome(&db, outcome).await.unwrap();
    let read = store.outcomes_for_parent(&db, "r").await.unwrap();
    assert_eq!(read.len(), 1, "an upsert: recorded once");
    assert_eq!(read[0].status, OutcomeStatus::Done);
    let unowned = OwnedTerminal {
        task_id: "r.1",
        worker_id: "w",
        claim_epoch: None,
        status: QueueStatus::Completed,
    };
    assert_eq!(
        store.set_terminal_status_owned(&db, unowned).await.unwrap(),
        TerminalWrite::NoRow
    );
}
