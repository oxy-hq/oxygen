//! [`DurableRunLedger`] and [`DurableRunWakes`], agentic-runtime's adapters of
//! the kernel `RunLedger` and `RunWakes` ports (domains AC0b, AC1b): the run
//! record the orchestrator drives, over the functions it calls today, and the
//! in-process wake-ups and status cache of a [`RuntimeState`].
//!
//! A thin delegation, never new SQL, so a row written through the port is the
//! row the direct call writes (`tests/integration/run_ledger_test.rs` pins it
//! both ways). The ledger holds nothing; only the wakes hold the state.

use std::sync::Arc;

use agentic_core::run_ledger::{
    LedgerChildEnd, LedgerChildRun, LedgerError, LedgerEvent, LedgerEvents, LedgerRun,
    LedgerSuspend, LedgerSuspension, LedgerTerminal, RunLedger, RunLedgerTx, RunStatus, RunWakes,
    Transition,
};
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr};
use serde_json::Value;

use crate::lifecycle::crud;
use crate::lifecycle::entity::run;
use crate::lifecycle::state::RuntimeState;

/// The run record over Postgres. Stateless: the connection comes with each
/// call.
#[derive(Debug, Clone, Copy, Default)]
pub struct DurableRunLedger;

/// `state`'s wake-ups and status cache.
#[derive(Clone)]
pub struct DurableRunWakes {
    state: Arc<RuntimeState>,
}

impl DurableRunWakes {
    pub fn new(state: Arc<RuntimeState>) -> Self {
        Self { state }
    }
}

fn fail(run_id: &str) -> impl FnOnce(DbErr) -> LedgerError + '_ {
    move |e| LedgerError::new(run_id, e)
}

/// A run row as the ledger hands it: what the orchestrator and a resuming
/// executor read of it.
pub fn ledger_run(r: run::Model) -> LedgerRun {
    LedgerRun {
        id: r.id,
        parent_run_id: r.parent_run_id,
        task_status: r.task_status,
        task_metadata: r.task_metadata,
        attempt: r.attempt,
        source_type: r.source_type,
        question: r.question,
        metadata: r.metadata,
    }
}

#[async_trait::async_trait]
impl RunLedger<DatabaseConnection> for DurableRunLedger {
    async fn run(
        &self,
        db: &DatabaseConnection,
        run_id: &str,
    ) -> Result<Option<LedgerRun>, LedgerError> {
        let run = crud::get_run(db, run_id).await.map_err(fail(run_id))?;
        Ok(run.map(ledger_run))
    }

    async fn task_tree(
        &self,
        db: &DatabaseConnection,
        root_run_id: &str,
    ) -> Result<Vec<LedgerRun>, LedgerError> {
        let tree = crud::load_task_tree(db, root_run_id)
            .await
            .map_err(fail(root_run_id))?;
        Ok(tree.into_iter().map(ledger_run).collect())
    }

    async fn max_event_seq(
        &self,
        db: &DatabaseConnection,
        run_id: &str,
    ) -> Result<i64, LedgerError> {
        crud::get_max_seq(db, run_id).await.map_err(fail(run_id))
    }

    async fn suspension(
        &self,
        db: &DatabaseConnection,
        run_id: &str,
    ) -> Result<Option<LedgerSuspension>, LedgerError> {
        let found = crud::get_suspension_with_start(db, run_id)
            .await
            .map_err(fail(run_id))?;
        Ok(found.map(|(started_at, resume_data)| LedgerSuspension {
            started_at,
            resume_data,
        }))
    }

    async fn append_event(
        &self,
        db: &DatabaseConnection,
        event: LedgerEvent<'_>,
    ) -> Result<(), LedgerError> {
        let LedgerEvent {
            run_id,
            seq,
            event_type,
            payload,
            attempt,
        } = event;
        crud::insert_event(db, run_id, seq, event_type, payload, attempt)
            .await
            .map_err(fail(run_id))
    }

    async fn transition(
        &self,
        db: &DatabaseConnection,
        run_id: &str,
        to: Transition<'_>,
    ) -> Result<(), LedgerError> {
        crud::transition_run(
            db,
            run_id,
            to.task_status,
            to.task_metadata,
            to.answer,
            to.error_message,
        )
        .await
        .map_err(fail(run_id))
    }

    async fn set_status(
        &self,
        db: &DatabaseConnection,
        run_id: &str,
        task_status: &str,
        task_metadata: Option<Value>,
    ) -> Result<(), LedgerError> {
        crud::update_task_status(db, run_id, task_status, task_metadata)
            .await
            .map_err(fail(run_id))
    }

    async fn set_status_merging_metadata(
        &self,
        db: &DatabaseConnection,
        run_id: &str,
        task_status: &str,
        task_metadata: Option<Value>,
    ) -> Result<(), LedgerError> {
        crud::update_task_status_merging_metadata(db, run_id, task_status, task_metadata)
            .await
            .map_err(fail(run_id))
    }

    async fn mark_done(
        &self,
        db: &DatabaseConnection,
        run_id: &str,
        answer: &str,
        metadata_patch: Option<Value>,
    ) -> Result<(), LedgerError> {
        crud::update_run_done(db, run_id, answer, metadata_patch)
            .await
            .map_err(fail(run_id))
    }

    async fn mark_failed(
        &self,
        db: &DatabaseConnection,
        run_id: &str,
        error: &str,
    ) -> Result<(), LedgerError> {
        crud::update_run_failed(db, run_id, error)
            .await
            .map_err(fail(run_id))
    }

    async fn suspend(
        &self,
        db: &DatabaseConnection,
        suspend: LedgerSuspend<'_>,
    ) -> Result<(), LedgerError> {
        let LedgerSuspend {
            run_id,
            task_status,
            task_metadata,
            prompt,
            suggestions,
            resume_data,
        } = suspend;
        crud::suspend_with_data_txn(
            db,
            run_id,
            task_status,
            task_metadata,
            prompt,
            suggestions,
            resume_data,
        )
        .await
        .map_err(fail(run_id))
    }

    async fn insert_child(
        &self,
        db: &DatabaseConnection,
        child: LedgerChildRun<'_>,
    ) -> Result<(), LedgerError> {
        let LedgerChildRun {
            child_run_id,
            parent_run_id,
            question,
            source_type,
            attempt,
            task_metadata,
        } = child;
        crud::insert_child_run(
            db,
            child_run_id,
            parent_run_id,
            question,
            source_type,
            attempt,
            task_metadata,
        )
        .await
        .map_err(fail(child_run_id))
    }

    async fn max_child_counter(
        &self,
        db: &DatabaseConnection,
        root_run_id: &str,
    ) -> Result<u64, LedgerError> {
        crud::get_max_child_counter(db, root_run_id)
            .await
            .map_err(fail(root_run_id))
    }

    async fn owning_root(
        &self,
        db: &DatabaseConnection,
        task_id: &str,
    ) -> Result<Option<String>, LedgerError> {
        crud::owning_run_id(db, task_id)
            .await
            .map_err(fail(task_id))
    }

    async fn fail_unheld_tree(
        &self,
        db: &DatabaseConnection,
        root_run_id: &str,
        error: &str,
    ) -> Result<bool, LedgerError> {
        crud::fail_unheld_tree(db, root_run_id, error)
            .await
            .map_err(fail(root_run_id))
    }
}

#[async_trait::async_trait]
impl RunLedgerTx<DatabaseTransaction> for DurableRunLedger {
    async fn complete_child(
        &self,
        tx: &DatabaseTransaction,
        end: LedgerChildEnd<'_>,
    ) -> Result<(), LedgerError> {
        crud::complete_child_run(
            tx,
            end.run_id,
            end.task_status,
            end.answer,
            end.error_message,
        )
        .await
        .map_err(fail(end.run_id))
    }

    async fn fail_tree(
        &self,
        tx: &DatabaseTransaction,
        run_id: &str,
        error: &str,
    ) -> Result<(), LedgerError> {
        crud::fail_tree(tx, run_id, error)
            .await
            .map_err(fail(run_id))
    }

    async fn set_terminal(
        &self,
        tx: &DatabaseTransaction,
        end: LedgerTerminal<'_>,
    ) -> Result<(), LedgerError> {
        crud::set_run_terminal(tx, end.run_id, end.task_status, end.answer, end.error)
            .await
            .map_err(fail(end.run_id))
    }

    async fn append_events(
        &self,
        tx: &DatabaseTransaction,
        events: LedgerEvents<'_>,
    ) -> Result<(), LedgerError> {
        crud::append_events_after_last(tx, events.run_id, events.events, events.attempt)
            .await
            .map_err(fail(events.run_id))
    }
}

/// A ledger error back as the store's own, for a caller that still answers in
/// `DbErr`: the `DbErr` the adapter wrapped when there is one (so a caller
/// still tells a missing row from any other failure), its text otherwise.
pub(crate) fn ledger_db_err(e: LedgerError) -> DbErr {
    match e.source.downcast::<DbErr>() {
        Ok(db_err) => *db_err,
        Err(other) => DbErr::Custom(format!("run ledger, run {}: {other}", e.run_id)),
    }
}

impl RunWakes for DurableRunWakes {
    fn notify(&self, run_id: &str) {
        self.state.notify(run_id);
    }

    fn register_notifier(&self, run_id: &str) {
        self.state.register_notifier(run_id);
    }

    fn deregister_notifier(&self, run_id: &str) {
        self.state.deregister_notifier(run_id);
    }

    fn record_status(&self, run_id: &str, status: RunStatus) {
        self.state.statuses.insert(run_id.to_string(), status);
    }

    fn recorded_status(&self, run_id: &str) -> Option<RunStatus> {
        self.state.statuses.get(run_id).map(|r| r.value().clone())
    }
}
