use super::*;
use agentic_core::delegation::{ClaimEpoch, SuspendReason, TaskSpec};
use agentic_core::human_input::SuspendedRunData;
use agentic_core::transport::{CoordinatorTransport, TransportError, WorkerTransport};
use async_trait::async_trait;
use oxy_airconductor::transport::LocalTransport;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Delegates everything to a `LocalTransport`, but records the heartbeat
/// token it minted for each task so a test can ask whether the worker
/// cancelled it.
struct HeartbeatSpy {
    inner: Arc<LocalTransport>,
    tokens: Arc<Mutex<HashMap<String, CancellationToken>>>,
}

#[async_trait]
impl WorkerTransport for HeartbeatSpy {
    async fn recv_assignment(&self) -> Option<TaskAssignment> {
        self.inner.recv_assignment().await
    }
    async fn send(&self, msg: WorkerMessage) -> Result<(), TransportError> {
        self.inner.send(msg).await
    }
    fn cancellation_token(&self, task_id: &str, claim_epoch: ClaimEpoch) -> CancellationToken {
        self.inner.cancellation_token(task_id, claim_epoch)
    }
    fn spawn_heartbeat(
        &self,
        task_id: &str,
        _claim_epoch: ClaimEpoch,
        _interval: Duration,
    ) -> CancellationToken {
        let token = CancellationToken::new();
        self.tokens
            .lock()
            .unwrap()
            .insert(task_id.to_string(), token.clone());
        token
    }
}

/// Reports `Done` and stops — the claim is given up.
struct DoneExecutor;

#[async_trait]
impl TaskExecutor for DoneExecutor {
    async fn execute(&self, _assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let (event_tx, event_rx) = mpsc::channel(4);
        let (outcome_tx, outcome_rx) = mpsc::channel(4);
        tokio::spawn(async move {
            let _ = outcome_tx
                .send(TaskOutcome::Done {
                    answer: "done".into(),
                    metadata: None,
                })
                .await;
            drop(event_tx);
        });
        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel: CancellationToken::new(),
            answers: None,
        })
    }
}

/// The shape of every delegating step: report `Suspended`, then drop both
/// senders. The claim stays ours; the child task is what runs next.
struct SuspendingExecutor;

#[async_trait]
impl TaskExecutor for SuspendingExecutor {
    async fn execute(&self, _assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let (event_tx, event_rx) = mpsc::channel(4);
        let (outcome_tx, outcome_rx) = mpsc::channel(4);
        tokio::spawn(async move {
            let _ = outcome_tx
                .send(TaskOutcome::Suspended {
                    reason: SuspendReason::HumanInput { questions: vec![] },
                    resume_data: SuspendedRunData {
                        from_state: "workflow_decision".into(),
                        original_input: "q".into(),
                        trace_id: "trace".into(),
                        stage_data: serde_json::json!({}),
                        question: "waiting on a child".into(),
                        suggestions: vec![],
                    },
                    trace_id: "trace".into(),
                })
                .await;
            drop(event_tx);
        });
        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel: CancellationToken::new(),
            answers: None,
        })
    }
}

/// Run one task to its first outcome and return the heartbeat token the
/// worker was handed for it.
async fn drive_one(executor: Arc<dyn TaskExecutor>, task_id: &str) -> CancellationToken {
    let inner = LocalTransport::with_defaults();
    let tokens: Arc<Mutex<HashMap<String, CancellationToken>>> = Default::default();
    let spy = Arc::new(HeartbeatSpy {
        inner: inner.clone(),
        tokens: tokens.clone(),
    });
    tokio::spawn(async move {
        let worker = Worker::new(spy as Arc<dyn WorkerTransport>, executor);
        worker.run().await;
    });

    (&*inner as &dyn CoordinatorTransport)
        .assign(TaskAssignment {
            task_id: task_id.into(),
            parent_task_id: None,
            run_id: task_id.into(),
            spec: TaskSpec::Agent {
                agent_id: "a".into(),
                question: "q".into(),
                extra: None,
            },
            policy: None,
            claim_epoch: agentic_core::NO_CLAIM,
        })
        .await
        .unwrap();

    // Wait for the first outcome — by then `handle_task` has made its
    // cancel-or-keep decision (the executor drops its outcome sender
    // immediately after, and the decision precedes `event_fwd.await`).
    loop {
        match (&*inner as &dyn CoordinatorTransport).recv().await {
            Some(WorkerMessage::Outcome { .. }) => break,
            Some(_) => continue,
            None => panic!("transport closed before any outcome"),
        }
    }
    tokens
        .lock()
        .unwrap()
        .get(task_id)
        .cloned()
        .expect("worker must spawn a heartbeat for an assigned task")
}

/// The control. A terminal outcome gives the claim up, so the ticker must
/// stop — if this ever stops holding, the test below proves nothing.
#[tokio::test]
async fn terminal_outcome_cancels_the_heartbeat() {
    let token = drive_one(Arc::new(DoneExecutor), "t-done").await;
    tokio::time::timeout(Duration::from_secs(5), token.cancelled())
        .await
        .expect("a Done outcome must cancel the heartbeat ticker");
}

/// The regression. Suspending keeps the claim, so the ticker must survive:
/// it is the only thing telling the reaper this row is parked rather than
/// abandoned.
#[tokio::test]
async fn suspension_keeps_the_heartbeat_alive() {
    let token = drive_one(Arc::new(SuspendingExecutor), "t-suspend").await;
    assert!(
        tokio::time::timeout(Duration::from_millis(500), token.cancelled())
            .await
            .is_err(),
        "a suspended task still holds its claim; cancelling the heartbeat here \
         freezes last_heartbeat and the reaper re-queues a task that is merely \
         waiting on a child"
    );
}
