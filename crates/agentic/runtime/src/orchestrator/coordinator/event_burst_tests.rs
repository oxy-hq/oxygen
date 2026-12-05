//! A burst of worker events lands as one insert per run, in order, with
//! contiguous `seq`s, and is written before anything that came after it.
//!
//! The ledger is a recording fake and the database a disconnected handle:
//! these flows (events, a root's `Done` or `Failed`) write only through the
//! ledger and the wakes, and any other port they reached would panic or fail.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentic_core::delegation::TaskOutcome;
use agentic_core::run_ledger::{
    LedgerChildRun, LedgerError, LedgerEvent, LedgerEventBatch, LedgerRun, LedgerSuspend,
    LedgerSuspension, RunLedger, RunStatus, RunWakes, Transition,
};
use agentic_core::run_observers::RunObservers;
use agentic_core::transport::{CoordinatorTransport, WorkerMessage, WorkerTransport};
use sea_orm::DatabaseConnection;
use serde_json::{Value, json};

use super::MAX_BURST;
use crate::orchestrator::coordinator::{Coordinator, CoordinatorPorts, TaskNode, TaskStatus};
use crate::orchestrator::task_queue::DurableTaskQueue;
use crate::orchestrator::transport::LocalTransport;
use crate::run_ledger::DurableRunLedger;

const ROOT: &str = "run-root";

/// One write the coordinator made through the ledger, in order.
#[derive(Debug, Clone, PartialEq)]
enum Op {
    /// `append_event_batch`: the run and its `(seq, event_type, payload)` rows.
    Batch(String, Vec<(i64, String, Value)>),
    /// `append_event`: one row.
    Row(String, i64, String),
    Done(String),
    Failed(String),
}

/// A ledger that records what it is asked to write. It can refuse every
/// batch, and one row by its `seq`.
#[derive(Default)]
struct RecordingLedger {
    ops: Mutex<Vec<Op>>,
    refuse_batches: bool,
    refuse_seq: Option<i64>,
}

impl RecordingLedger {
    fn ops(&self) -> Vec<Op> {
        self.ops.lock().unwrap().clone()
    }

    fn record(&self, op: Op) {
        self.ops.lock().unwrap().push(op);
    }
}

fn refused(run_id: &str) -> LedgerError {
    LedgerError::new(run_id, "refused by the test")
}

const UNREACHED: &str = "an event burst writes events, and a root's end its status";

#[async_trait::async_trait]
impl RunLedger<DatabaseConnection> for RecordingLedger {
    async fn run(&self, _: &DatabaseConnection, _: &str) -> Result<Option<LedgerRun>, LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn task_tree(
        &self,
        _: &DatabaseConnection,
        _: &str,
    ) -> Result<Vec<LedgerRun>, LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn max_event_seq(&self, _: &DatabaseConnection, _: &str) -> Result<i64, LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn suspension(
        &self,
        _: &DatabaseConnection,
        _: &str,
    ) -> Result<Option<LedgerSuspension>, LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn append_event(
        &self,
        _: &DatabaseConnection,
        event: LedgerEvent<'_>,
    ) -> Result<(), LedgerError> {
        if self.refuse_seq == Some(event.seq) {
            return Err(refused(event.run_id));
        }
        self.record(Op::Row(
            event.run_id.to_string(),
            event.seq,
            event.event_type.to_string(),
        ));
        Ok(())
    }
    async fn append_event_batch(
        &self,
        _: &DatabaseConnection,
        batch: LedgerEventBatch<'_>,
    ) -> Result<(), LedgerError> {
        if self.refuse_batches {
            return Err(refused(batch.run_id));
        }
        self.record(Op::Batch(batch.run_id.to_string(), batch.events.to_vec()));
        Ok(())
    }
    async fn transition(
        &self,
        _: &DatabaseConnection,
        _: &str,
        _: Transition<'_>,
    ) -> Result<(), LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn set_status(
        &self,
        _: &DatabaseConnection,
        _: &str,
        _: &str,
        _: Option<Value>,
    ) -> Result<(), LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn set_status_merging_metadata(
        &self,
        _: &DatabaseConnection,
        _: &str,
        _: &str,
        _: Option<Value>,
    ) -> Result<(), LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn mark_done(
        &self,
        _: &DatabaseConnection,
        run_id: &str,
        _: &str,
        _: Option<Value>,
    ) -> Result<(), LedgerError> {
        self.record(Op::Done(run_id.to_string()));
        Ok(())
    }
    async fn mark_failed(
        &self,
        _: &DatabaseConnection,
        run_id: &str,
        _: &str,
    ) -> Result<(), LedgerError> {
        self.record(Op::Failed(run_id.to_string()));
        Ok(())
    }
    async fn suspend(
        &self,
        _: &DatabaseConnection,
        _: LedgerSuspend<'_>,
    ) -> Result<(), LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn insert_child(
        &self,
        _: &DatabaseConnection,
        _: LedgerChildRun<'_>,
    ) -> Result<(), LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn max_child_counter(&self, _: &DatabaseConnection, _: &str) -> Result<u64, LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn owning_root(
        &self,
        _: &DatabaseConnection,
        _: &str,
    ) -> Result<Option<String>, LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn fail_unheld_tree(
        &self,
        _: &DatabaseConnection,
        _: &str,
        _: &str,
    ) -> Result<bool, LedgerError> {
        unreachable!("{UNREACHED}")
    }
}

/// Wakes that count how often each run's streams were rung.
#[derive(Default)]
struct CountingWakes {
    rung: Mutex<Vec<String>>,
}

impl CountingWakes {
    fn rung(&self, run_id: &str) -> usize {
        self.rung
            .lock()
            .unwrap()
            .iter()
            .filter(|r| *r == run_id)
            .count()
    }
}

impl RunWakes for CountingWakes {
    fn notify(&self, run_id: &str) {
        self.rung.lock().unwrap().push(run_id.to_string());
    }
    fn register_notifier(&self, _: &str) {}
    fn deregister_notifier(&self, _: &str) {}
    fn record_status(&self, _: &str, _: RunStatus) {}
    fn recorded_status(&self, _: &str) -> Option<RunStatus> {
        None
    }
}

struct Harness {
    coordinator: Coordinator,
    transport: Arc<LocalTransport>,
    ledger: Arc<RecordingLedger>,
    wakes: Arc<CountingWakes>,
}

fn harness(ledger: RecordingLedger) -> Harness {
    let ledger = Arc::new(ledger);
    let wakes = Arc::new(CountingWakes::default());
    let ports = CoordinatorPorts {
        ledger: ledger.clone(),
        ledger_tx: Arc::new(DurableRunLedger),
        store: Arc::new(DurableTaskQueue),
        store_tx: Arc::new(DurableTaskQueue),
        wakes: wakes.clone(),
        observers: RunObservers::none(),
    };
    let transport = LocalTransport::new(8, 2 * MAX_BURST);
    let mut coordinator = Coordinator::new(DatabaseConnection::default(), ports, transport.clone())
        .with_drain_timeout(Duration::from_millis(20));
    coordinator.register_root(ROOT.to_string(), 0);
    Harness {
        coordinator,
        transport,
        ledger,
        wakes,
    }
}

fn event(task_id: &str, event_type: &str, payload: Value) -> WorkerMessage {
    WorkerMessage::Event {
        task_id: task_id.to_string(),
        event_type: event_type.to_string(),
        payload,
    }
}

fn token(i: usize) -> WorkerMessage {
    event(ROOT, "llm_token", json!({ "token": format!("t{i}") }))
}

fn outcome(outcome: TaskOutcome) -> WorkerMessage {
    WorkerMessage::Outcome {
        task_id: ROOT.to_string(),
        outcome,
        claim_epoch: agentic_core::NO_CLAIM,
    }
}

fn done() -> WorkerMessage {
    outcome(TaskOutcome::Done {
        answer: "42".to_string(),
        metadata: None,
    })
}

async fn send_all(transport: &LocalTransport, msgs: impl IntoIterator<Item = WorkerMessage>) {
    for msg in msgs {
        WorkerTransport::send(transport, msg).await.unwrap();
    }
}

/// Every row of `run_id` the ledger was asked to write, in order.
fn rows_of(ops: &[Op], run_id: &str) -> Vec<(i64, String)> {
    ops.iter()
        .flat_map(|op| match op {
            Op::Batch(r, rows) if r == run_id => rows
                .iter()
                .map(|(seq, t, _)| (*seq, t.clone()))
                .collect::<Vec<_>>(),
            Op::Row(r, seq, t) if r == run_id => vec![(*seq, t.clone())],
            _ => Vec::new(),
        })
        .collect()
}

fn batch_sizes(ops: &[Op]) -> Vec<usize> {
    ops.iter()
        .filter_map(|op| match op {
            Op::Batch(_, rows) => Some(rows.len()),
            _ => None,
        })
        .collect()
}

/// 300 tokens and the terminal `done` event, then the root's outcome: two
/// inserts (a full burst, then the rest), every row in arrival order with
/// `seq` 0..=300, and the run marked done only after both.
#[tokio::test(start_paused = true)]
async fn a_token_storm_lands_as_a_few_inserts_in_order() {
    let mut h = harness(RecordingLedger::default());
    let tokens = 300;
    let mut msgs: Vec<WorkerMessage> = (0..tokens).map(token).collect();
    msgs.push(event(ROOT, "done", json!({})));
    msgs.push(done());
    send_all(&h.transport, msgs).await;

    h.coordinator.run().await;

    let ops = h.ledger.ops();
    assert_eq!(batch_sizes(&ops), [MAX_BURST, tokens + 1 - MAX_BURST]);
    let rows = rows_of(&ops, ROOT);
    let seqs: Vec<i64> = rows.iter().map(|(seq, _)| *seq).collect();
    assert_eq!(seqs, (0..=tokens as i64).collect::<Vec<_>>());
    assert!(rows[..tokens].iter().all(|(_, t)| t == "llm_token"));
    assert_eq!(rows[tokens].1, "done");
    let payloads: Vec<Value> = ops
        .iter()
        .filter_map(|op| match op {
            Op::Batch(_, rows) => Some(rows.iter().map(|(_, _, p)| p.clone())),
            _ => None,
        })
        .flatten()
        .take(tokens)
        .collect();
    let expected: Vec<Value> = (0..tokens)
        .map(|i| json!({ "token": format!("t{i}") }))
        .collect();
    assert_eq!(payloads, expected, "tokens keep their arrival order");
    assert_eq!(ops.last(), Some(&Op::Done(ROOT.to_string())));
    assert!(
        h.wakes.rung(ROOT) < 10,
        "streams rung per write, not per event: {}",
        h.wakes.rung(ROOT)
    );
}

/// The events before a failure are written before it, and the
/// coordinator's own `task_failed` is numbered after them.
#[tokio::test(start_paused = true)]
async fn a_burst_is_written_before_the_outcome_behind_it() {
    let mut h = harness(RecordingLedger::default());
    let mut msgs: Vec<WorkerMessage> = (0..3).map(token).collect();
    msgs.push(outcome(TaskOutcome::Failed("boom".to_string())));
    send_all(&h.transport, msgs).await;

    h.coordinator.run().await;

    let tokens = |seqs: std::ops::Range<i64>| {
        seqs.map(|seq| (seq, "llm_token".to_string()))
            .collect::<Vec<_>>()
    };
    let ops = h.ledger.ops();
    assert!(matches!(&ops[0], Op::Batch(r, rows) if r == ROOT && rows.len() == 3));
    assert_eq!(rows_of(&ops[..1], ROOT), tokens(0..3));
    assert_eq!(
        ops[1..],
        [
            Op::Row(ROOT.to_string(), 3, "task_failed".to_string()),
            Op::Failed(ROOT.to_string()),
        ]
    );
}

/// The loop ends on the root's outcome with events still queued behind it
/// (the `done` event can trail its outcome): the drain writes them, as a
/// burst, after the outcome and before the coordinator returns.
#[tokio::test(start_paused = true)]
async fn events_behind_the_last_outcome_are_written_on_the_way_out() {
    let mut h = harness(RecordingLedger::default());
    let mut msgs: Vec<WorkerMessage> = (0..2).map(token).collect();
    msgs.push(done());
    msgs.extend((2..5).map(token));
    msgs.push(event(ROOT, "done", json!({})));
    send_all(&h.transport, msgs).await;

    h.coordinator.run().await;

    let ops = h.ledger.ops();
    assert_eq!(batch_sizes(&ops), [2, 4]);
    assert!(matches!(&ops[1], Op::Done(r) if r == ROOT));
    let seqs: Vec<i64> = rows_of(&ops, ROOT).iter().map(|(s, _)| *s).collect();
    assert_eq!(seqs, (0..6).collect::<Vec<_>>());
    assert!(
        h.coordinator.held.is_none(),
        "nothing is left held on the way out"
    );
}

/// A refused batch is written again a row at a time, so the one row the
/// store rejects costs only itself.
#[tokio::test(start_paused = true)]
async fn a_refused_batch_loses_only_the_row_the_store_rejects() {
    let mut h = harness(RecordingLedger {
        refuse_batches: true,
        refuse_seq: Some(2),
        ..Default::default()
    });
    send_all(&h.transport, (0..5).map(token)).await;
    let Some(WorkerMessage::Event {
        task_id,
        event_type,
        payload,
    }) = h.transport.recv().await
    else {
        panic!("the first message is an event");
    };

    h.coordinator
        .handle_event_burst(task_id, event_type, payload)
        .await;

    let seqs: Vec<i64> = rows_of(&h.ledger.ops(), ROOT)
        .iter()
        .map(|(s, _)| *s)
        .collect();
    assert_eq!(seqs, [0, 1, 3, 4]);
    assert_eq!(h.wakes.rung(ROOT), 1);
}

/// A child's events are numbered on its own run and, wrapped, on its
/// ancestor's, interleaved with the ancestor's own events in arrival order;
/// a burst stops at the first message that is not an event and leaves what
/// follows it in the transport.
#[tokio::test(start_paused = true)]
async fn a_childs_events_reach_its_ancestor_in_the_same_burst() {
    let mut h = harness(RecordingLedger::default());
    let child = format!("{ROOT}.1");
    h.coordinator.tasks.insert(
        child.clone(),
        TaskNode {
            run_id: child.clone(),
            parent_task_id: Some(ROOT.to_string()),
            status: TaskStatus::Running,
            suspend_data: None,
            next_seq: 0,
            suspended_at: None,
            original_spec: None,
            loop_iteration: None,
        },
    );
    h.coordinator.tasks.get_mut(ROOT).unwrap().next_seq = 10;
    send_all(
        &h.transport,
        [
            event(&child, "llm_token", json!({ "token": "c0" })),
            event(ROOT, "state_enter", json!({})),
            event(&child, "llm_token", json!({ "token": "c1" })),
            done(),
            event(ROOT, "after", json!({})),
        ],
    )
    .await;
    let Some(WorkerMessage::Event {
        task_id,
        event_type,
        payload,
    }) = h.transport.recv().await
    else {
        panic!("the first message is an event");
    };

    h.coordinator
        .handle_event_burst(task_id, event_type, payload)
        .await;

    let ops = h.ledger.ops();
    assert_eq!(batch_sizes(&ops), [2, 3], "one insert per run");
    assert_eq!(
        rows_of(&ops, &child),
        [(0, "llm_token".to_string()), (1, "llm_token".to_string())]
    );
    assert_eq!(
        rows_of(&ops, ROOT),
        [
            (10, "delegation_event".to_string()),
            (11, "state_enter".to_string()),
            (12, "delegation_event".to_string()),
        ]
    );
    let Op::Batch(_, root_rows) = &ops[1] else {
        panic!("the root's rows are one batch");
    };
    assert_eq!(
        root_rows[0].2,
        json!({
            "child_task_id": child,
            "inner_event_type": "llm_token",
            "inner": { "token": "c0" },
        })
    );
    assert!(matches!(
        h.coordinator.held,
        Some(WorkerMessage::Outcome { .. })
    ));
    assert!(matches!(
        h.transport.try_recv(),
        Some(WorkerMessage::Event { event_type, .. }) if event_type == "after"
    ));
}
