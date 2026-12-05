//! The port is usable as a trait object over any handle, and its vocabulary
//! says what the orchestrator needs of it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::json;

use super::*;

/// A ledger over an in-memory map of runs: the handle is the map.
#[derive(Default)]
struct Rows(Mutex<HashMap<String, LedgerRun>>);

struct InMemory {
    statuses: Mutex<HashMap<String, RunStatus>>,
}

#[async_trait::async_trait]
impl RunLedger<Rows> for InMemory {
    async fn run(&self, db: &Rows, run_id: &str) -> Result<Option<LedgerRun>, LedgerError> {
        Ok(db.0.lock().unwrap().get(run_id).cloned())
    }

    async fn task_tree(&self, db: &Rows, root: &str) -> Result<Vec<LedgerRun>, LedgerError> {
        let rows = db.0.lock().unwrap();
        Ok(rows
            .values()
            .filter(|r| r.id == root || r.id.starts_with(&format!("{root}.")))
            .cloned()
            .collect())
    }

    async fn max_event_seq(&self, _db: &Rows, _run_id: &str) -> Result<i64, LedgerError> {
        Ok(0)
    }

    async fn suspension(
        &self,
        _db: &Rows,
        _run_id: &str,
    ) -> Result<Option<LedgerSuspension>, LedgerError> {
        Ok(None)
    }

    async fn append_event(&self, _db: &Rows, _event: LedgerEvent<'_>) -> Result<(), LedgerError> {
        Ok(())
    }

    async fn append_event_batch(
        &self,
        _db: &Rows,
        _batch: LedgerEventBatch<'_>,
    ) -> Result<(), LedgerError> {
        Ok(())
    }

    async fn transition(
        &self,
        db: &Rows,
        run_id: &str,
        to: Transition<'_>,
    ) -> Result<(), LedgerError> {
        let mut rows = db.0.lock().unwrap();
        let row = rows
            .get_mut(run_id)
            .ok_or_else(|| LedgerError::new(run_id, "no such run"))?;
        row.task_status = Some(to.task_status.to_string());
        if to.task_metadata.is_some() {
            row.task_metadata = to.task_metadata;
        }
        Ok(())
    }

    async fn set_status(
        &self,
        db: &Rows,
        run_id: &str,
        task_status: &str,
        task_metadata: Option<Value>,
    ) -> Result<(), LedgerError> {
        let to = Transition {
            task_status,
            task_metadata,
            ..Default::default()
        };
        self.transition(db, run_id, to).await
    }

    async fn set_status_merging_metadata(
        &self,
        db: &Rows,
        run_id: &str,
        task_status: &str,
        task_metadata: Option<Value>,
    ) -> Result<(), LedgerError> {
        self.set_status(db, run_id, task_status, task_metadata)
            .await
    }

    async fn mark_done(
        &self,
        db: &Rows,
        run_id: &str,
        _answer: &str,
        _patch: Option<Value>,
    ) -> Result<(), LedgerError> {
        self.set_status(db, run_id, "done", None).await
    }

    async fn mark_failed(&self, db: &Rows, run_id: &str, _error: &str) -> Result<(), LedgerError> {
        self.set_status(db, run_id, "failed", None).await
    }

    async fn suspend(&self, db: &Rows, suspend: LedgerSuspend<'_>) -> Result<(), LedgerError> {
        self.set_status_merging_metadata(
            db,
            suspend.run_id,
            suspend.task_status,
            suspend.task_metadata,
        )
        .await
    }

    async fn insert_child(&self, db: &Rows, child: LedgerChildRun<'_>) -> Result<(), LedgerError> {
        let mut rows = db.0.lock().unwrap();
        if !rows.contains_key(child.parent_run_id) {
            return Err(LedgerError::new(child.child_run_id, "no parent run"));
        }
        rows.insert(
            child.child_run_id.to_string(),
            LedgerRun {
                id: child.child_run_id.to_string(),
                parent_run_id: Some(child.parent_run_id.to_string()),
                task_status: Some("running".into()),
                task_metadata: child.task_metadata,
                attempt: child.attempt,
                source_type: Some(child.source_type.to_string()),
                question: child.question.to_string(),
                metadata: None,
            },
        );
        Ok(())
    }

    async fn max_child_counter(&self, db: &Rows, root: &str) -> Result<u64, LedgerError> {
        let rows = db.0.lock().unwrap();
        Ok(rows
            .keys()
            .filter_map(|id| id.strip_prefix(&format!("{root}.")))
            .filter_map(|n| n.parse::<u64>().ok())
            .max()
            .unwrap_or(0))
    }

    async fn owning_root(&self, db: &Rows, task_id: &str) -> Result<Option<String>, LedgerError> {
        let root = task_id.split('.').next().unwrap_or(task_id);
        Ok(db
            .0
            .lock()
            .unwrap()
            .contains_key(root)
            .then(|| root.to_string()))
    }

    async fn fail_unheld_tree(
        &self,
        db: &Rows,
        root_run_id: &str,
        _error: &str,
    ) -> Result<bool, LedgerError> {
        let mut rows = db.0.lock().unwrap();
        let held = rows
            .get(root_run_id)
            .is_none_or(|r| r.task_status.as_deref() == Some("done"));
        if held {
            return Ok(false);
        }
        for row in rows.values_mut() {
            if row.id == root_run_id || row.id.starts_with(&format!("{root_run_id}.")) {
                row.task_status = Some("failed".into());
            }
        }
        Ok(true)
    }
}

#[async_trait::async_trait]
impl RunLedgerTx<Rows> for InMemory {
    async fn complete_child(&self, tx: &Rows, end: LedgerChildEnd<'_>) -> Result<(), LedgerError> {
        let mut rows = tx.0.lock().unwrap();
        let row = rows
            .get_mut(end.run_id)
            .ok_or_else(|| LedgerError::new(end.run_id, "no such run"))?;
        row.task_status = Some(end.task_status.to_string());
        Ok(())
    }

    async fn fail_tree(&self, tx: &Rows, run_id: &str, _error: &str) -> Result<(), LedgerError> {
        for row in tx.0.lock().unwrap().values_mut() {
            let in_tree = row.id == run_id || row.id.starts_with(&format!("{run_id}."));
            if in_tree && row.task_status.as_deref() != Some("done") {
                row.task_status = Some("failed".into());
            }
        }
        Ok(())
    }

    async fn set_terminal(&self, tx: &Rows, end: LedgerTerminal<'_>) -> Result<(), LedgerError> {
        let mut rows = tx.0.lock().unwrap();
        let row = rows
            .get_mut(end.run_id)
            .ok_or_else(|| LedgerError::new(end.run_id, "no such run"))?;
        row.task_status = Some(end.task_status.to_string());
        Ok(())
    }

    async fn append_events(
        &self,
        _tx: &Rows,
        _events: LedgerEvents<'_>,
    ) -> Result<(), LedgerError> {
        Ok(())
    }
}

impl RunWakes for InMemory {
    fn notify(&self, _run_id: &str) {}

    fn register_notifier(&self, _run_id: &str) {}

    fn deregister_notifier(&self, _run_id: &str) {}

    fn record_status(&self, run_id: &str, status: RunStatus) {
        self.statuses
            .lock()
            .unwrap()
            .insert(run_id.to_string(), status);
    }

    fn recorded_status(&self, run_id: &str) -> Option<RunStatus> {
        self.statuses.lock().unwrap().get(run_id).cloned()
    }
}

fn run(id: &str) -> LedgerRun {
    LedgerRun {
        id: id.into(),
        parent_run_id: None,
        task_status: Some("running".into()),
        task_metadata: None,
        attempt: 0,
        source_type: Some("analytics".into()),
        question: "q".into(),
        metadata: None,
    }
}

#[tokio::test]
async fn the_orchestrator_drives_a_run_through_the_trait_object() {
    let both = Arc::new(InMemory {
        statuses: Mutex::default(),
    });
    let ledger: Arc<dyn RunLedger<Rows>> = both.clone();
    let wakes: Arc<dyn RunWakes> = both.clone();
    let db = Rows::default();
    db.0.lock().unwrap().insert("r".into(), run("r"));
    db.0.lock().unwrap().insert("r.1".into(), run("r.1"));
    db.0.lock().unwrap().insert("s".into(), run("s"));

    ledger
        .set_status_merging_metadata(
            &db,
            "r",
            "delegating",
            Some(json!({ "child_task_ids": ["r.1"] })),
        )
        .await
        .unwrap();
    ledger.mark_done(&db, "r.1", "42", None).await.unwrap();
    wakes.record_status("r", RunStatus::Done);

    let mut tree = ledger.task_tree(&db, "r").await.unwrap();
    tree.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(
        tree.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["r", "r.1"],
        "the tree is the root and its children, not a sibling run"
    );
    assert_eq!(tree[0].task_status.as_deref(), Some("delegating"));
    assert_eq!(tree[1].task_status.as_deref(), Some("done"));
    assert!(matches!(wakes.recorded_status("r"), Some(RunStatus::Done)));
    assert!(wakes.recorded_status("r.1").is_none());
}

/// A child goes in under its parent, and the counter after it is its number.
#[tokio::test]
async fn a_child_is_created_under_its_parent_and_counted() {
    let ledger: Arc<dyn RunLedger<Rows>> = Arc::new(InMemory {
        statuses: Mutex::default(),
    });
    let db = Rows::default();
    db.0.lock().unwrap().insert("r".into(), run("r"));
    let child = |id| LedgerChildRun {
        child_run_id: id,
        parent_run_id: "r",
        question: "q",
        source_type: "analytics",
        attempt: 0,
        task_metadata: None,
    };
    ledger.insert_child(&db, child("r.3")).await.unwrap();
    assert_eq!(ledger.max_child_counter(&db, "r").await.unwrap(), 3);
    let orphan = LedgerChildRun {
        parent_run_id: "gone",
        ..child("gone.1")
    };
    assert_eq!(
        ledger.insert_child(&db, orphan).await.unwrap_err().run_id,
        "gone.1"
    );
}

#[tokio::test]
async fn a_write_to_a_missing_run_is_an_error_naming_the_run() {
    let ledger = InMemory {
        statuses: Mutex::default(),
    };
    let err = ledger
        .mark_failed(&Rows::default(), "gone", "boom")
        .await
        .unwrap_err();
    assert_eq!(err.run_id, "gone");
}

#[test]
fn only_done_failed_and_cancelled_are_terminal() {
    assert!(RunStatus::Done.is_terminal());
    assert!(RunStatus::Failed("x".into()).is_terminal());
    assert!(RunStatus::Cancelled.is_terminal());
    assert!(!RunStatus::Running.is_terminal());
    assert!(!RunStatus::Suspended { questions: vec![] }.is_terminal());
}

/// A dead-lettered task's root is failed with its tree unless it is already
/// done; a child ends inside the caller's transaction.
#[tokio::test]
async fn an_unheld_tree_fails_whole_and_a_child_ends_in_the_transaction() {
    let both = Arc::new(InMemory {
        statuses: Mutex::default(),
    });
    let ledger: Arc<dyn RunLedger<Rows>> = both.clone();
    let tx_ledger: Arc<dyn RunLedgerTx<Rows>> = both;
    let db = Rows::default();
    for id in ["r", "r.1", "d", "s"] {
        db.0.lock().unwrap().insert(id.into(), run(id));
    }
    db.0.lock().unwrap().get_mut("d").unwrap().task_status = Some("done".into());

    assert_eq!(
        ledger.owning_root(&db, "r.1").await.unwrap().as_deref(),
        Some("r")
    );
    assert!(ledger.owning_root(&db, "gone.1").await.unwrap().is_none());
    assert!(ledger.fail_unheld_tree(&db, "r", "dead").await.unwrap());
    assert!(!ledger.fail_unheld_tree(&db, "d", "dead").await.unwrap());
    assert_eq!(
        db.0.lock().unwrap()["r.1"].task_status.as_deref(),
        Some("failed")
    );

    tx_ledger
        .complete_child(
            &db,
            LedgerChildEnd {
                run_id: "d",
                task_status: "cancelled",
                answer: None,
                error_message: Some("stop"),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        db.0.lock().unwrap()["d"].task_status.as_deref(),
        Some("cancelled")
    );
    tx_ledger.fail_tree(&db, "r", "retired").await.unwrap();
    tx_ledger
        .set_terminal(
            &db,
            LedgerTerminal {
                run_id: "s",
                task_status: "done",
                answer: Some("42"),
                error: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        db.0.lock().unwrap()["s"].task_status.as_deref(),
        Some("done")
    );
    assert_eq!(
        db.0.lock().unwrap()["r.1"].task_status.as_deref(),
        Some("failed")
    );
}
