//! Every attempt has an execution limit: a task that outlives it is stopped
//! through its cancel token and its run ends `failed`, naming the limit, or
//! the attempt is retried as its queue row's policy says. A task that ignores
//! the stop fails once and is never retried.
//!
//! The limits here are milliseconds because the clock is real (the queue is
//! Postgres); each is the thing under test, and every wait is on a condition.
//!
//! Design: `internal-docs/worker-fleet.md`, "Every attempt has an execution
//! limit".
//!
//! Run:
//!   cargo nextest run -p oxy-airconductor-worker --test integration -E 'test(execution_limit_test)'

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{
    BackoffStrategy, RetryPolicy, TaskAssignment, TaskOutcome, TaskPolicy, TaskSpec,
};
use agentic_core::execution_limit::{ExecutionLimit, is_unstopped_timeout};
use agentic_core::task_executor::TaskExecutor;
use agentic_core::transport::{CoordinatorTransport, WorkerTransport};
use agentic_runtime::crud;
use agentic_runtime::state::RuntimeState;
use async_trait::async_trait;
use oxy_airconductor::crud as queue_crud;
use oxy_airconductor::transport::DurableTransport;
use oxy_airconductor_worker::worker::Worker;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::queue_support::test_db;

/// Generous: the machine running these is heavily loaded.
const SETTLE: Duration = Duration::from_secs(30);

const LIMIT: ExecutionLimit = ExecutionLimit {
    limit: Duration::from_millis(300),
    stop_grace: Duration::from_millis(500),
};

/// What an attempt does once it has started.
#[derive(Clone, Copy)]
enum Attempt {
    /// Runs until stopped, then ends `Cancelled`: a task that honours its token.
    HangsUntilStopped,
    /// Runs until the test releases it and never looks at its token.
    IgnoresItsStop,
    /// Ends `Done` at once.
    Succeeds,
}

/// Runs `first` on a run's first start and `then` on every later one, under
/// [`LIMIT`] for the first start only: a retry here is healthy work, and no
/// clock should be able to fail it on a slow machine.
struct Scripted {
    first: Attempt,
    then: Attempt,
    starts: AtomicUsize,
    /// Asked for once per claim, before `execute`: the attempt being claimed.
    claims: AtomicUsize,
    /// Fires to let an [`Attempt::IgnoresItsStop`] finish, long after it was
    /// failed.
    release: CancellationToken,
}

impl Scripted {
    fn new(first: Attempt, then: Attempt) -> Arc<Self> {
        Arc::new(Self {
            first,
            then,
            starts: AtomicUsize::new(0),
            claims: AtomicUsize::new(0),
            release: CancellationToken::new(),
        })
    }

    fn starts(&self) -> usize {
        self.starts.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl TaskExecutor for Scripted {
    async fn execute(&self, _assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let attempt = match self.starts.fetch_add(1, Ordering::SeqCst) {
            0 => self.first,
            _ => self.then,
        };
        let (_event_tx, events) = mpsc::channel(1);
        let (outcome_tx, outcomes) = mpsc::channel(4);
        let cancel = CancellationToken::new();
        let stopped = cancel.clone();
        let release = self.release.clone();
        tokio::spawn(async move {
            // Held for the attempt's life, as a real driver holds its sender.
            let _event_tx = _event_tx;
            let done = TaskOutcome::Done {
                answer: "ok".into(),
                metadata: None,
            };
            match attempt {
                Attempt::HangsUntilStopped => {
                    stopped.cancelled().await;
                    let _ = outcome_tx.send(TaskOutcome::Cancelled).await;
                }
                Attempt::IgnoresItsStop => {
                    release.cancelled().await;
                    let _ = outcome_tx.send(done).await;
                }
                Attempt::Succeeds => {
                    let _ = outcome_tx.send(done).await;
                }
            }
        });
        Ok(ExecutingTask {
            events,
            outcomes,
            cancel,
            answers: None,
        })
    }

    fn execution_limit(&self, _assignment: &TaskAssignment) -> Option<ExecutionLimit> {
        (self.claims.fetch_add(1, Ordering::SeqCst) == 0).then_some(LIMIT)
    }
}

fn retry(max_retries: u32) -> TaskPolicy {
    TaskPolicy {
        retry: Some(RetryPolicy {
            max_retries,
            backoff: BackoffStrategy::Fixed { delay_ms: 1 },
            retry_on: Vec::new(),
        }),
        fallback_targets: Vec::new(),
    }
}

/// Drive a new run's root with a real coordinator and worker over one scoped
/// durable transport, as recovery drives a queued run. `policy` goes on the
/// root's queue row, and the transport honours it. `false` if the coordinator
/// is still waiting after [`SETTLE`].
async fn drive(
    db: &DatabaseConnection,
    run_id: &str,
    executor: Arc<Scripted>,
    policy: Option<TaskPolicy>,
) -> bool {
    crud::insert_run(db, run_id, "q", None, "analytics", None, uuid::Uuid::nil())
        .await
        .unwrap();
    let transport =
        DurableTransport::new_scoped(db.clone(), run_id.to_string(), &crate::dead_letter_ports());
    let mut coordinator = crate::new_coordinator(
        db.clone(),
        Arc::new(RuntimeState::telling_nobody()),
        transport.clone() as Arc<dyn CoordinatorTransport>,
    );
    let spec = TaskSpec::Agent {
        agent_id: "test-agent".into(),
        question: "q".into(),
        extra: None,
    };
    coordinator
        .submit_root(run_id.to_string(), spec)
        .await
        .unwrap();
    if let Some(policy) = policy {
        db.execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE agentic_task_queue SET policy = $2 WHERE task_id = $1",
            [run_id.into(), serde_json::to_value(&policy).unwrap().into()],
        ))
        .await
        .unwrap();
        transport.retry_failed_root();
    }
    let worker = Worker::new(transport.clone() as Arc<dyn WorkerTransport>, executor);
    let worker_handle = tokio::spawn(async move { worker.run().await });
    let finished = tokio::time::timeout(SETTLE, async move { coordinator.run().await })
        .await
        .is_ok();
    transport.retire_worker_loop();
    let _ = tokio::time::timeout(Duration::from_secs(5), worker_handle).await;
    finished
}

async fn queue_row(
    db: &DatabaseConnection,
    task_id: &str,
) -> oxy_airconductor::entity::task_queue::Model {
    queue_crud::get_queue_entry(db, task_id)
        .await
        .unwrap()
        .expect("queue row")
}

async fn run_row(db: &DatabaseConnection, run_id: &str) -> agentic_runtime::entity::run::Model {
    crud::get_run(db, run_id).await.unwrap().expect("run row")
}

/// The `detail` of the history row that took the task into `failed`.
async fn failed_transition_detail(db: &DatabaseConnection, task_id: &str) -> Option<String> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT detail FROM agentic_task_transitions \
             WHERE task_id = $1 AND to_status = 'failed' ORDER BY id DESC LIMIT 1",
            [task_id.into()],
        ))
        .await
        .unwrap()
        .expect("a transition into failed");
    row.try_get("", "detail").unwrap()
}

/// No policy: the attempt is stopped at its limit and the run fails, saying
/// so on the run, on the queue row and in the task's history.
#[tokio::test]
async fn a_task_past_its_limit_is_stopped_and_its_run_fails_naming_the_limit() {
    let db = test_db().await.expect("test db");
    let run_id = format!("limit-fail-{}", uuid::Uuid::new_v4());
    let executor = Scripted::new(Attempt::HangsUntilStopped, Attempt::Succeeds);

    let finished = drive(&db, &run_id, executor.clone(), None).await;

    assert!(
        finished,
        "the hung task was never ended: its run is still in flight"
    );
    let timed_out = "timed out: stopped after its 300 ms execution limit";
    let run = run_row(&db, &run_id).await;
    assert_eq!(run.task_status.as_deref(), Some("failed"));
    let error = run.error_message.unwrap_or_default();
    assert!(
        error.contains(timed_out),
        "the run does not say why: {error}"
    );
    let row = queue_row(&db, &run_id).await;
    assert_eq!(row.queue_status, "failed");
    assert_eq!(row.retry_attempt, 0);
    assert_eq!(row.last_error.as_deref(), Some(timed_out));
    assert_eq!(
        failed_transition_detail(&db, &run_id).await.as_deref(),
        Some(timed_out)
    );
    assert_eq!(
        executor.starts(),
        1,
        "nothing retries a task with no policy"
    );
}

/// With a policy, the stopped attempt goes back to the queue and the next
/// one runs: the run ends `done`, and the row remembers why it retried.
#[tokio::test]
async fn a_timed_out_attempt_that_stopped_is_retried_per_its_policy() {
    let db = test_db().await.expect("test db");
    let run_id = format!("limit-retry-{}", uuid::Uuid::new_v4());
    let executor = Scripted::new(Attempt::HangsUntilStopped, Attempt::Succeeds);

    let finished = drive(&db, &run_id, executor.clone(), Some(retry(2))).await;

    assert!(finished, "the retry never finished the run");
    let run = run_row(&db, &run_id).await;
    assert_eq!(
        run.task_status.as_deref(),
        Some("done"),
        "{:?}",
        run.error_message
    );
    assert_eq!(executor.starts(), 2);
    let row = queue_row(&db, &run_id).await;
    assert_eq!(row.queue_status, "completed");
    assert_eq!(row.retry_attempt, 1);
    assert_eq!(
        row.last_error.as_deref(),
        Some("timed out: stopped after its 300 ms execution limit")
    );
}

/// A task that ignores its stop may still be running, so its failure is
/// final whatever the policy allows, and the worker lets go of the attempt
/// instead of waiting on it.
#[tokio::test]
async fn a_task_that_ignores_its_stop_fails_once_and_is_never_retried() {
    let db = test_db().await.expect("test db");
    let run_id = format!("limit-hung-{}", uuid::Uuid::new_v4());
    let executor = Scripted::new(Attempt::IgnoresItsStop, Attempt::Succeeds);

    let finished = drive(&db, &run_id, executor.clone(), Some(retry(3))).await;

    assert!(
        finished,
        "the worker is still waiting on a task that will never answer its stop"
    );
    let run = run_row(&db, &run_id).await;
    assert_eq!(run.task_status.as_deref(), Some("failed"));
    let error = run.error_message.unwrap_or_default();
    assert!(error.contains("timed out: still running"), "{error}");
    assert_eq!(
        executor.starts(),
        1,
        "a second attempt ran beside the first"
    );
    let row = queue_row(&db, &run_id).await;
    assert_eq!(
        (row.queue_status.as_str(), row.retry_attempt),
        ("failed", 0)
    );
    let recorded = row.last_error.unwrap_or_default();
    assert!(is_unstopped_timeout(&recorded), "{recorded}");

    // Let the abandoned attempt end. Nobody reads what it reports, and the
    // queue would refuse it: `operator_control_test` in `oxy-airconductor`
    // holds that fence.
    executor.release.cancel();
}
