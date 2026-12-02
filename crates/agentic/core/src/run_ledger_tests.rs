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

    fn notify(&self, _run_id: &str) {}

    fn register_notifier(&self, _run_id: &str) {}

    fn deregister_notifier(&self, _run_id: &str) {}

    fn record_status(&self, run_id: &str, status: RunStatus) {
        self.statuses
            .lock()
            .unwrap()
            .insert(run_id.to_string(), status);
    }
}

fn run(id: &str) -> LedgerRun {
    LedgerRun {
        id: id.into(),
        parent_run_id: None,
        task_status: Some("running".into()),
        task_metadata: None,
        attempt: 0,
    }
}

#[tokio::test]
async fn the_orchestrator_drives_a_run_through_the_trait_object() {
    let ledger: Arc<dyn RunLedger<Rows>> = Arc::new(InMemory {
        statuses: Mutex::default(),
    });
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
    ledger.record_status("r", RunStatus::Done);

    let mut tree = ledger.task_tree(&db, "r").await.unwrap();
    tree.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(
        tree.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["r", "r.1"],
        "the tree is the root and its children, not a sibling run"
    );
    assert_eq!(tree[0].task_status.as_deref(), Some("delegating"));
    assert_eq!(tree[1].task_status.as_deref(), Some("done"));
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
