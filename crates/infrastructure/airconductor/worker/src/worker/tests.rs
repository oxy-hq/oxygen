use super::*;
use agentic_core::delegation::TaskSpec;
use agentic_core::transport::{CoordinatorTransport, WorkerTransport};
use async_trait::async_trait;
use oxy_airconductor::transport::LocalTransport;
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Helper: coordinator-side trait reference.
fn coord(t: &LocalTransport) -> &dyn CoordinatorTransport {
    t
}

/// Mock executor that emits a few events and returns Done.
struct MockExecutor;

#[async_trait]
impl TaskExecutor for MockExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let (event_tx, event_rx) = mpsc::channel(16);
        let (outcome_tx, outcome_rx) = mpsc::channel(4);
        let cancel = CancellationToken::new();

        let task_id = assignment.task_id.clone();
        tokio::spawn(async move {
            for i in 0..3 {
                let _ = event_tx
                    .send(("test_event".into(), json!({"index": i, "task": &task_id})))
                    .await;
            }
            drop(event_tx);
            let _ = outcome_tx
                .send(TaskOutcome::Done {
                    answer: format!("done:{task_id}"),
                    metadata: None,
                })
                .await;
        });

        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel,
            answers: None,
        })
    }
}

/// Mock executor that always fails.
struct FailingExecutor;

#[async_trait]
impl TaskExecutor for FailingExecutor {
    async fn execute(&self, _assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        Err("executor error".into())
    }
}

#[tokio::test]
async fn test_worker_pulls_and_executes() {
    let transport = LocalTransport::with_defaults();
    let _worker = Worker::new(
        transport.clone() as Arc<dyn WorkerTransport>,
        Arc::new(MockExecutor),
    );

    let worker_handle = tokio::spawn({
        let worker = Worker::new(
            transport.clone() as Arc<dyn WorkerTransport>,
            Arc::new(MockExecutor),
        );
        async move { worker.run().await }
    });

    coord(&transport)
        .assign(TaskAssignment {
            task_id: "t1".into(),
            parent_task_id: None,
            run_id: "r1".into(),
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

    // Collect events and outcome.
    let mut events = vec![];
    loop {
        match coord(&transport).recv().await {
            Some(WorkerMessage::Event { event_type, .. }) => events.push(event_type),
            Some(WorkerMessage::Outcome { outcome, .. }) => {
                assert!(matches!(outcome, TaskOutcome::Done { .. }));
                break;
            }
            Some(WorkerMessage::Defer { .. }) => {
                panic!("unexpected defer in this test")
            }
            None => panic!("transport closed unexpectedly"),
        }
    }
    // 3 events from MockExecutor plus the lifecycle
    // `worker_task_claimed` the worker emits on claim.
    assert_eq!(events.len(), 4);
    assert_eq!(events[0], "worker_task_claimed");

    // Drop transport sender to shut down worker.
    drop(transport);
    drop(worker_handle);
}

/// Executor that logs from inside `execute` — the stand-in for every
/// `worker` / `coordinator` line that used to reach HyperDX with no span.
struct LoggingExecutor;

#[async_trait]
impl TaskExecutor for LoggingExecutor {
    async fn execute(&self, _assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        tracing::info!(target: "worker", "executing inside the task");
        Err("stop here; the span is what is under test".into())
    }
}

/// Records, for every event, the chain of spans it was emitted inside and
/// the `task_id` / `run_id` those spans carry.
mod capture {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id};
    use tracing::{Event, Subscriber};
    use tracing_subscriber::Layer;
    use tracing_subscriber::layer::Context;
    use tracing_subscriber::registry::LookupSpan;

    /// A span's name and its recorded fields.
    pub type SpanRecord = (String, HashMap<String, String>);
    /// An event's message and the spans it was emitted inside, innermost first.
    pub type EventRecord = (String, Vec<SpanRecord>);

    #[derive(Default, Clone)]
    pub struct Seen {
        pub events: Arc<Mutex<Vec<EventRecord>>>,
    }

    struct Fields(HashMap<String, String>);
    impl Visit for Fields {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            self.0
                .insert(field.name().to_string(), format!("{value:?}"));
        }
        fn record_str(&mut self, field: &Field, value: &str) {
            self.0.insert(field.name().to_string(), value.to_string());
        }
    }

    impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Seen {
        fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
            let mut fields = Fields(HashMap::new());
            attrs.record(&mut fields);
            if let Some(span) = ctx.span(id) {
                span.extensions_mut().insert(fields.0);
            }
        }

        fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
            let mut msg = Fields(HashMap::new());
            event.record(&mut msg);
            let chain = ctx
                .event_scope(event)
                .map(|scope| {
                    scope
                        .map(|span| {
                            let fields = span
                                .extensions()
                                .get::<HashMap<String, String>>()
                                .cloned()
                                .unwrap_or_default();
                            (span.name().to_string(), fields)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let message = msg.0.remove("message").unwrap_or_default();
            self.events.lock().unwrap().push((message, chain));
        }
    }
}

/// The durable task is the root of its own trace, keyed by the ids the
/// queue and the product console use. Before `handle_task` was
/// instrumented, every line below it had no span at all — which is what
/// `oxy-worker`'s 0% trace-id coverage in HyperDX was measuring.
///
/// Current-thread runtime on purpose: `set_default` is thread-local, and
/// `Worker::run` spawns `handle_task`, so a multi-thread runtime could run
/// the task on a thread that never saw this subscriber and pass vacuously.
#[tokio::test(flavor = "current_thread")]
async fn a_task_runs_inside_an_agentic_task_span_carrying_its_ids() {
    use tracing_subscriber::layer::SubscriberExt;

    let seen = capture::Seen::default();
    let subscriber = tracing_subscriber::registry().with(seen.clone());
    let _guard = tracing::subscriber::set_default(subscriber);

    let transport = LocalTransport::with_defaults();
    tokio::spawn({
        let transport = transport.clone();
        async move {
            Worker::new(
                transport as Arc<dyn WorkerTransport>,
                Arc::new(LoggingExecutor),
            )
            .run()
            .await;
        }
    });
    coord(&transport)
        .assign(TaskAssignment {
            task_id: "task-7".into(),
            parent_task_id: Some("task-6".into()),
            run_id: "run-42".into(),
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
    // The executor fails, so the worker reports an outcome and returns.
    loop {
        match coord(&transport).recv().await {
            Some(WorkerMessage::Outcome { .. }) => break,
            Some(_) => continue,
            None => panic!("transport closed before the task reported"),
        }
    }

    let events = seen.events.lock().unwrap().clone();
    let (_, chain) = events
        .iter()
        .find(|(msg, _)| msg == "executing inside the task")
        .expect("the executor's line was captured");
    let (name, fields) = chain
        .first()
        .expect("the executor's line was emitted inside a span — it had none before");
    assert_eq!(name, "agentic_task");
    assert_eq!(fields.get("task_id").map(String::as_str), Some("task-7"));
    assert_eq!(fields.get("run_id").map(String::as_str), Some("run-42"));
    assert_eq!(
        fields.get("parent_task_id").map(String::as_str),
        Some("task-6")
    );
    assert_eq!(
        chain.len(),
        1,
        "a claimed task is the root of its own trace, not a child of the claim loop: {chain:?}"
    );
}

#[tokio::test]
async fn test_worker_executor_error() {
    let transport = LocalTransport::with_defaults();

    tokio::spawn({
        let transport = transport.clone();
        async move {
            let worker = Worker::new(
                transport as Arc<dyn WorkerTransport>,
                Arc::new(FailingExecutor),
            );
            worker.run().await;
        }
    });

    coord(&transport)
        .assign(TaskAssignment {
            task_id: "t1".into(),
            parent_task_id: None,
            run_id: "r1".into(),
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

    // Should get a Failed outcome. Drain lifecycle events first.
    loop {
        match coord(&transport).recv().await {
            Some(WorkerMessage::Event { .. }) => continue,
            Some(WorkerMessage::Outcome {
                outcome: TaskOutcome::Failed(msg),
                ..
            }) => {
                assert_eq!(msg, "executor error");
                break;
            }
            other => panic!("expected Failed outcome, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn test_worker_suspended_outcome() {
    use agentic_core::delegation::SuspendReason;
    use agentic_core::human_input::SuspendedRunData;

    /// Executor that emits Suspended for Agent specs, Done for Resume specs.
    struct SuspendingExecutor;

    #[async_trait]
    impl TaskExecutor for SuspendingExecutor {
        async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
            let (event_tx, event_rx) = mpsc::channel(16);
            let (outcome_tx, outcome_rx) = mpsc::channel(4);
            let cancel = CancellationToken::new();

            let task_id = assignment.task_id.clone();
            let spec = assignment.spec.clone();
            tokio::spawn(async move {
                let _ = event_tx
                    .send(("test_event".into(), json!({"task": &task_id})))
                    .await;
                drop(event_tx);
                match spec {
                    TaskSpec::Agent { .. } => {
                        let _ = outcome_tx
                            .send(TaskOutcome::Suspended {
                                reason: SuspendReason::HumanInput { questions: vec![] },
                                resume_data: SuspendedRunData {
                                    from_state: "clarifying".into(),
                                    original_input: "test".into(),
                                    trace_id: "t1".into(),
                                    stage_data: json!({}),
                                    question: "what?".into(),
                                    suggestions: vec![],
                                },
                                trace_id: "t1".into(),
                            })
                            .await;
                    }
                    TaskSpec::Resume { .. } => {
                        let _ = outcome_tx
                            .send(TaskOutcome::Done {
                                answer: "resumed-done".into(),
                                metadata: None,
                            })
                            .await;
                    }
                    _ => {
                        let _ = outcome_tx
                            .send(TaskOutcome::Failed("unsupported spec".into()))
                            .await;
                    }
                }
            });

            Ok(ExecutingTask {
                events: event_rx,
                outcomes: outcome_rx,
                cancel,
                answers: None,
            })
        }
    }

    let transport = LocalTransport::with_defaults();
    tokio::spawn({
        let transport = transport.clone();
        async move {
            let worker = Worker::new(
                transport as Arc<dyn WorkerTransport>,
                Arc::new(SuspendingExecutor),
            );
            worker.run().await;
        }
    });

    // Assign an Agent task → should get Suspended outcome.
    coord(&transport)
        .assign(TaskAssignment {
            task_id: "t1".into(),
            parent_task_id: None,
            run_id: "r1".into(),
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

    let mut got_event = false;
    let got_suspended;
    loop {
        match coord(&transport).recv().await {
            Some(WorkerMessage::Event { .. }) => {
                got_event = true;
            }
            Some(WorkerMessage::Outcome {
                outcome: TaskOutcome::Suspended { .. },
                ..
            }) => {
                got_suspended = true;
                break;
            }
            other => panic!("unexpected: {other:?}"),
        }
    }
    assert!(got_event, "should have received at least one event");
    assert!(got_suspended, "should have received Suspended outcome");

    // Now assign a Resume task → should get Done outcome.
    coord(&transport)
        .assign(TaskAssignment {
            task_id: "t1".into(),
            parent_task_id: None,
            run_id: "r1".into(),
            spec: TaskSpec::Resume {
                run_id: "r1".into(),
                resume_data: agentic_core::human_input::SuspendedRunData {
                    from_state: "clarifying".into(),
                    original_input: "test".into(),
                    trace_id: "t1".into(),
                    stage_data: json!({}),
                    question: "what?".into(),
                    suggestions: vec![],
                },
                answer: "the answer".into(),
            },
            policy: None,
            claim_epoch: agentic_core::NO_CLAIM,
        })
        .await
        .unwrap();

    let mut got_resume_event = false;
    loop {
        match coord(&transport).recv().await {
            Some(WorkerMessage::Event { .. }) => {
                got_resume_event = true;
            }
            Some(WorkerMessage::Outcome {
                outcome: TaskOutcome::Done { answer, .. },
                ..
            }) => {
                assert_eq!(answer, "resumed-done");
                break;
            }
            other => panic!("unexpected on resume: {other:?}"),
        }
    }
    assert!(
        got_resume_event,
        "should have received event from resumed task"
    );
}

#[tokio::test]
async fn test_worker_cancellation() {
    let transport = LocalTransport::with_defaults();

    struct WaitingExecutor;

    #[async_trait]
    impl TaskExecutor for WaitingExecutor {
        async fn execute(&self, _assignment: TaskAssignment) -> Result<ExecutingTask, String> {
            let (_event_tx, event_rx) = mpsc::channel(1);
            let (outcome_tx, outcome_rx) = mpsc::channel(4);
            let cancel = CancellationToken::new();

            let cancel_clone = cancel.clone();
            tokio::spawn(async move {
                cancel_clone.cancelled().await;
                let _ = outcome_tx.send(TaskOutcome::Cancelled).await;
            });

            Ok(ExecutingTask {
                events: event_rx,
                outcomes: outcome_rx,
                cancel,
                answers: None,
            })
        }
    }

    tokio::spawn({
        let transport = transport.clone();
        async move {
            let worker = Worker::new(
                transport as Arc<dyn WorkerTransport>,
                Arc::new(WaitingExecutor),
            );
            worker.run().await;
        }
    });

    coord(&transport)
        .assign(TaskAssignment {
            task_id: "t1".into(),
            parent_task_id: None,
            run_id: "r1".into(),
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

    // Give the worker a moment to start the task.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    coord(&transport).cancel("t1").await.unwrap();

    // Should get Cancelled outcome. Drain any lifecycle events
    // (worker_task_claimed) that arrive before the outcome.
    loop {
        match coord(&transport).recv().await {
            Some(WorkerMessage::Event { .. }) => continue,
            Some(WorkerMessage::Outcome {
                outcome: TaskOutcome::Cancelled,
                ..
            }) => break,
            other => panic!("expected Cancelled outcome, got {other:?}"),
        }
    }
}

/// Asserts the per-worker `inflight` semaphore caps concurrent
/// execution: with `max_inflight = 2` and 5 assigned tasks, only 2
/// should begin executing until earlier ones finish. Without the
/// semaphore, all 5 would run concurrently (the pre-fix behaviour
/// that lets a wide fan-out stampede the executor pool).
#[tokio::test]
async fn test_worker_inflight_cap_backpressures_claims() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Executor that bumps a counter on execute and parks until
    /// `release` hands it a permit. `Semaphore` (not `Notify`) is
    /// used because Notify only ever stores 1 permit — sending 5
    /// `notify_one()` calls back-to-back would lose four of them
    /// and the test would deadlock on the third task.
    struct CountingExecutor {
        inflight: Arc<AtomicUsize>,
        peak: Arc<AtomicUsize>,
        release: Arc<Semaphore>,
    }

    #[async_trait]
    impl TaskExecutor for CountingExecutor {
        async fn execute(&self, _assignment: TaskAssignment) -> Result<ExecutingTask, String> {
            let (_event_tx, event_rx) = mpsc::channel(1);
            let (outcome_tx, outcome_rx) = mpsc::channel(4);
            let cancel = CancellationToken::new();
            let current = self.inflight.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(current, Ordering::SeqCst);
            let release = Arc::clone(&self.release);
            let inflight = Arc::clone(&self.inflight);
            tokio::spawn(async move {
                let permit = release.acquire().await.unwrap();
                permit.forget();
                inflight.fetch_sub(1, Ordering::SeqCst);
                let _ = outcome_tx
                    .send(TaskOutcome::Done {
                        answer: "ok".into(),
                        metadata: None,
                    })
                    .await;
            });
            Ok(ExecutingTask {
                events: event_rx,
                outcomes: outcome_rx,
                cancel,
                answers: None,
            })
        }
    }

    let transport = LocalTransport::with_defaults();
    let inflight = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    // Start at 0 permits; the test releases tasks one-by-one below.
    let release = Arc::new(Semaphore::new(0));

    tokio::spawn({
        let transport = transport.clone();
        let inflight = Arc::clone(&inflight);
        let peak = Arc::clone(&peak);
        let release = Arc::clone(&release);
        async move {
            let worker = Worker::with_max_inflight(
                transport as Arc<dyn WorkerTransport>,
                Arc::new(CountingExecutor {
                    inflight,
                    peak,
                    release,
                }),
                2,
            );
            worker.run().await;
        }
    });

    // Queue 5 tasks; the per-worker cap is 2.
    for i in 0..5 {
        coord(&transport)
            .assign(TaskAssignment {
                task_id: format!("t{i}"),
                parent_task_id: None,
                run_id: "r1".into(),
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
    }

    // Give the worker time to claim + try to spawn all 5. With
    // backpressure, only 2 should make it into `execute` before
    // they have to wait for permits to free up.
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    assert_eq!(
        inflight.load(Ordering::SeqCst),
        2,
        "with cap=2, only 2 tasks should be in flight"
    );

    // Drip-release one task at a time and drain its outcome before
    // releasing the next. This proves a new task actually claimed
    // the freed slot rather than the worker having queued all 5
    // up-front.
    for _ in 0..5 {
        release.add_permits(1);
        loop {
            match coord(&transport).recv().await {
                Some(WorkerMessage::Event { .. }) => continue,
                Some(WorkerMessage::Outcome {
                    outcome: TaskOutcome::Done { .. },
                    ..
                }) => break,
                other => panic!("unexpected: {other:?}"),
            }
        }
    }
    assert_eq!(inflight.load(Ordering::SeqCst), 0);
    // The peak ever reached must respect the cap. >2 here would mean
    // the worker dispatched a new task without first acquiring a
    // permit — i.e. the backpressure was bypassed.
    assert!(
        peak.load(Ordering::SeqCst) <= 2,
        "peak in-flight was {}, must not exceed cap=2",
        peak.load(Ordering::SeqCst)
    );
}
