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
    /// Dedupe key -> the task that last took it.
    keys: Mutex<HashMap<String, String>>,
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

    async fn enqueue_once(
        &self,
        db: &Rows,
        task: NewTask<'_>,
        key: &DedupeKey,
    ) -> Result<Enqueued, QueueError> {
        if !key.belongs_to(task.spec) {
            return Err(QueueError::new(task.task_id, "key of another kind"));
        }
        let holder = db.keys.lock().unwrap().get(key.as_str()).cloned();
        if let Some(holder) = holder
            && let Some(live) = self
                .entry(db, &holder)
                .await?
                .filter(|e| e.status.is_live())
        {
            return Ok(Enqueued::Joined {
                task_id: live.task_id,
                run_id: live.run_id,
            });
        }
        self.enqueue(db, task).await?;
        db.keys
            .lock()
            .unwrap()
            .insert(key.as_str().to_string(), task.task_id.to_string());
        Ok(Enqueued::Queued)
    }

    async fn count_live_under(&self, db: &Rows, scope: &DedupeKey) -> Result<u64, QueueError> {
        let prefix = scope.child_prefix();
        let holders: Vec<String> = (db.keys.lock().unwrap().iter())
            .filter(|(key, _)| key.starts_with(&prefix))
            .map(|(_, task)| task.clone())
            .collect();
        let tasks = db.tasks.lock().unwrap();
        Ok(holders
            .iter()
            .filter(|t| tasks.get(*t).is_some_and(|e| e.status.is_live()))
            .count() as u64)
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

fn custom(kind: &str) -> TaskSpec {
    TaskSpec::Custom {
        kind: kind.into(),
        payload: serde_json::Value::Null,
    }
}

/// The kind leads the key, then each part in order.
#[test]
fn a_dedupe_key_is_the_kind_then_the_parts() {
    let key = DedupeKey::for_spec(&custom("react_memory_merge"), &["ws", "user"]);
    assert_eq!(key.as_str(), "custom/react_memory_merge:ws:user");
    let compile = TaskSpec::Compile {
        workspace_id: uuid::Uuid::nil(),
        git_sha: None,
        branch: None,
        promote: false,
        kind: None,
        owner_user_id: None,
        from_git: true,
    };
    assert_eq!(DedupeKey::for_spec(&compile, &[]).as_str(), "compile");
}

/// Separators inside a part are escaped, so parts cannot run into each other
/// and a part cannot forge another kind's namespace.
#[test]
fn a_separator_inside_a_part_does_not_make_two_keys_equal() {
    let spec = custom("k");
    let a = DedupeKey::for_spec(&spec, &["a:b", "c"]);
    let b = DedupeKey::for_spec(&spec, &["a", "b:c"]);
    assert_ne!(a, b);
    assert_eq!(a.as_str(), "custom/k:a%3Ab:c");
    // The escape character itself is escaped, so `%3A` spelled out is not `:`.
    let spelled = DedupeKey::for_spec(&spec, &["a%3Ab", "c"]);
    assert_ne!(spelled, a);
    assert_eq!(spelled.as_str(), "custom/k:a%253Ab:c");
    // A custom kind holding a separator stays inside its own namespace.
    let forged = DedupeKey::for_spec(&custom("k:x"), &[]);
    assert_ne!(forged, DedupeKey::for_spec(&spec, &["x"]));
    let slashed = DedupeKey::for_spec(&custom("k/x"), &[]);
    assert_eq!(slashed.as_str(), "custom/k%2Fx");
}

/// Two kinds with the same parts never share a key, and a key knows the kind
/// it was built for.
#[test]
fn a_dedupe_key_belongs_to_its_own_kind_only() {
    let merge = custom("react_memory_merge");
    let other = custom("quiet_summary");
    let a = DedupeKey::for_spec(&merge, &["ws"]);
    let b = DedupeKey::for_spec(&other, &["ws"]);
    assert_ne!(a.as_str(), b.as_str());
    assert!(a.belongs_to(&merge));
    assert!(!a.belongs_to(&other));
    assert!(!a.belongs_to(&spec()));
}

/// The refusal names why, for another kind and for a key past the cap, and is
/// `None` for a key at the cap.
#[test]
fn a_dedupe_key_refusal_names_its_reason() {
    let spec = custom("k");
    let own = DedupeKey::for_spec(&spec, &["ws"]);
    assert_eq!(own.refusal(&spec), None);
    let other = DedupeKey::for_spec(&custom("quiet_summary"), &["ws"]);
    assert!(other.refusal(&spec).unwrap().contains("another kind"));
    let prefix = "custom/k:".len();
    let at_cap = "x".repeat(MAX_DEDUPE_KEY_LEN - prefix);
    assert_eq!(DedupeKey::for_spec(&spec, &[&at_cap]).refusal(&spec), None);
    let over = format!("{at_cap}x");
    let reason = DedupeKey::for_spec(&spec, &[&over]).refusal(&spec).unwrap();
    assert!(reason.contains("longer than"), "{reason}");
}

/// Through the trait object: a second enqueue with a live key joins the
/// first, and a finished task frees the key.
#[tokio::test]
async fn a_live_key_joins_and_a_finished_one_queues_again() {
    let queue: Arc<dyn TaskQueue<Rows>> = Arc::new(InMemory);
    let db = Rows::default();
    let spec = custom("m");
    let key = DedupeKey::for_spec(&spec, &["ws"]);
    let task = |id: &'static str| NewTask {
        task_id: id,
        run_id: id,
        parent_task_id: None,
        spec: &spec,
        policy: None,
        scope: TaskScope::Global,
        available_at: None,
    };
    assert_eq!(
        queue.enqueue_once(&db, task("a"), &key).await.unwrap(),
        Enqueued::Queued
    );
    assert_eq!(
        queue.enqueue_once(&db, task("b"), &key).await.unwrap(),
        Enqueued::Joined {
            task_id: "a".into(),
            run_id: "a".into()
        }
    );
    assert!(queue.entry(&db, "b").await.unwrap().is_none());
    queue.cancel_for_run(&db, "a").await.unwrap();
    assert_eq!(
        queue.enqueue_once(&db, task("c"), &key).await.unwrap(),
        Enqueued::Queued
    );
    let wrong = DedupeKey::for_spec(&custom("other"), &["ws"]);
    assert!(queue.enqueue_once(&db, task("d"), &wrong).await.is_err());
}

/// A scope's prefix ends at a whole part: `["ws"]` is not a prefix of
/// `["ws2", …]`, and an escaped `:` inside a part never reads as a separator.
#[test]
fn a_child_prefix_ends_at_a_whole_part() {
    let spec = custom("m");
    let scope = DedupeKey::for_spec(&spec, &["ws"]);
    let prefix = scope.child_prefix();
    assert!(
        DedupeKey::for_spec(&spec, &["ws", "k"])
            .as_str()
            .starts_with(&prefix)
    );
    assert!(
        !DedupeKey::for_spec(&spec, &["ws2", "k"])
            .as_str()
            .starts_with(&prefix)
    );
    assert!(
        !DedupeKey::for_spec(&spec, &["ws:k"])
            .as_str()
            .starts_with(&prefix)
    );
    assert!(
        !scope.as_str().starts_with(&prefix),
        "the scope itself is not under it"
    );
}

/// Only live tasks under the scope count; a finished one frees its place.
#[tokio::test]
async fn live_tasks_under_a_scope_are_counted() {
    let queue: Arc<dyn TaskQueue<Rows>> = Arc::new(InMemory);
    let db = Rows::default();
    let spec = custom("m");
    let task = |id: &'static str| NewTask {
        task_id: id,
        run_id: id,
        parent_task_id: None,
        spec: &spec,
        policy: None,
        scope: TaskScope::Global,
        available_at: None,
    };
    for (id, parts) in [
        ("a", ["ws", "1"]),
        ("b", ["ws", "2"]),
        ("c", ["other", "1"]),
    ] {
        let key = DedupeKey::for_spec(&spec, &parts);
        let _ = queue.enqueue_once(&db, task(id), &key).await.unwrap();
    }
    let scope = DedupeKey::for_spec(&spec, &["ws"]);
    assert_eq!(queue.count_live_under(&db, &scope).await.unwrap(), 2);
    queue.cancel_for_run(&db, "a").await.unwrap();
    assert_eq!(queue.count_live_under(&db, &scope).await.unwrap(), 1);
}
