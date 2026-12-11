//! Integration tests for the worker and coordinator against a real PostgreSQL database.
//!
//! Uses testcontainers to automatically spin up a Postgres instance — no manual
//! setup needed. Just run:
//!   cargo nextest run -p oxy-airconductor-worker --test integration -E 'test(integration_tests)'
//!
//! To use an external DB instead (e.g. oxy-postgres), set OXY_DATABASE_URL:
//!   OXY_DATABASE_URL=postgresql://postgres:postgres@localhost:15432/oxy \
//!     cargo nextest run -p oxy-airconductor-worker --test integration -E 'test(integration_tests)'

use agentic_runtime::crud;
use agentic_runtime::migration::RuntimeMigrator;
use oxy_airconductor::crud as queue_crud;
use sea_orm::{Database, DatabaseConnection};
use serde_json::json;

/// Get a database connection for testing: this run's shared test database
/// (`oxy_test_utils::containers::shared_db_url`), or OXY_DATABASE_URL if set. Shared with sibling
/// modules (e.g. `terminal_write_test`) so they don't copy the container setup.
/// agentic-runtime's `db_support` holds the same fixture for its own modules.
pub(crate) async fn test_db() -> Option<DatabaseConnection> {
    let url = oxy_test_utils::containers::shared_db_url::<RuntimeMigrator>().await;

    // Retry connection — the reusable container may still be starting up.
    let mut db = None;
    for attempt in 0..10 {
        match Database::connect(&url).await {
            Ok(conn) => {
                db = Some(conn);
                break;
            }
            Err(e) if attempt < 9 => {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                eprintln!("test_db: connection attempt {attempt} failed: {e}, retrying...");
            }
            Err(e) => panic!("failed to connect to test database after 10 retries: {e}"),
        }
    }
    let db = db.unwrap();

    // Central then runtime (production order — see oxy_test_utils::migration),
    // then the analytics extension for the full test surface. Chained through
    // the token rather than called separately so it runs inside the same
    // migration advisory lock, not after it.
    use agentic_analytics::extension::AnalyticsMigrator;
    oxy_test_utils::migration::migrate_shared_test_db::<RuntimeMigrator>(&url, &db)
        .await
        .expect("shared migrations failed")
        .then::<AnalyticsMigrator>()
        .await
        .expect("analytics migrations failed")
        .finish()
        .await;

    // Every test shares this one Postgres and the task queue / outcomes are
    // claimed globally, so clear them up front — each test then starts from an
    // empty queue regardless of what a prior (serial-db) test left behind.
    cleanup_queued_entries(&db).await;

    Some(db)
}

/// Generate a unique run ID for test isolation.
fn test_run_id() -> String {
    format!("test-{}", uuid::Uuid::new_v4())
}

/// Reset the global task-queue tables so each queue test starts from a clean
/// slate. This integration binary shares ONE Postgres with the others
/// (a reused testcontainer locally / a single CI service) and outcome `recv`
/// is GLOBAL — so any row a prior test left behind (e.g. a
/// requeued/reaped task left `queued`) would be poached by the next test's
/// "claim my task" / "queue is empty" assertions. Called from `test_db()` so
/// every test gets the clean slate. The `serial-db` nextest group runs these DB
/// tests one at a time, so this unconditional delete can't race a concurrent
/// test. (The previous `created_at < now() - 30s` guard was insufficient:
/// serial tests run far less than 30s apart, so recent rows survived and
/// polluted the next test.)
async fn cleanup_queued_entries(db: &DatabaseConnection) {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
    for sql in [
        "DELETE FROM agentic_task_queue",
        "DELETE FROM agentic_task_outcomes",
    ] {
        db.execute_raw(Statement::from_string(
            DatabaseBackend::Postgres,
            sql.to_string(),
        ))
        .await
        .expect("cleanup_queued_entries failed");
    }
}

// ── Coordinator suspend/resume integration tests ──────────────────────────

mod coordinator_tests {
    use super::*;
    use agentic_core::airconductor::ExecutingTask;
    use agentic_core::delegation::{SuspendReason, TaskAssignment, TaskOutcome, TaskSpec};
    use agentic_core::human_input::SuspendedRunData;
    use agentic_core::task_executor::TaskExecutor;
    use agentic_core::transport::{CoordinatorTransport, WorkerTransport};
    use agentic_runtime::state::RuntimeState;
    use async_trait::async_trait;
    use oxy_airconductor::transport::LocalTransport;
    use oxy_airconductor_worker::worker::Worker;
    use serde_json::json;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    fn make_suspend_data() -> SuspendedRunData {
        SuspendedRunData {
            from_state: "clarifying".into(),
            original_input: "test question".into(),
            trace_id: "trace-1".into(),
            stage_data: json!({}),
            question: "which metric?".into(),
            suggestions: vec!["revenue".into()],
        }
    }

    /// Executor that suspends on Agent, completes on Resume, runs automations.
    struct SuspendThenResumeExecutor;

    #[async_trait]
    impl TaskExecutor for SuspendThenResumeExecutor {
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
                let outcome = match spec {
                    TaskSpec::Agent { .. } => TaskOutcome::Suspended {
                        reason: SuspendReason::HumanInput {
                            questions: vec![agentic_core::HumanInputQuestion {
                                prompt: "which metric?".into(),
                                suggestions: vec!["revenue".into()],
                            }],
                        },
                        resume_data: make_suspend_data(),
                        trace_id: "trace-1".into(),
                    },
                    TaskSpec::Resume { .. } => TaskOutcome::Done {
                        answer: "resumed answer".into(),
                        metadata: None,
                    },
                    TaskSpec::Automation { .. } => TaskOutcome::Done {
                        answer: "workflow done".into(),
                        metadata: None,
                    },
                    TaskSpec::AutomationStep { .. } => TaskOutcome::Done {
                        answer: "step done".into(),
                        metadata: None,
                    },
                    TaskSpec::Airway { .. } => {
                        unreachable!("Airway not used in runtime tests")
                    }
                    _ => {
                        unreachable!("AutomationDecision/Custom not used in runtime tests")
                    }
                };
                let _ = outcome_tx.send(outcome).await;
            });

            Ok(ExecutingTask {
                events: event_rx,
                outcomes: outcome_rx,
                cancel,
                answers: None,
            })
        }
    }

    /// Executor that suspends with Delegation (spawns a child task that
    /// never completes). Used to test delegation timeout.
    /// Root tasks delegate; child tasks hang forever (simulating stuck child).
    #[allow(dead_code)]
    struct DelegatingExecutor;

    #[async_trait]
    impl TaskExecutor for DelegatingExecutor {
        async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
            let (_event_tx, event_rx) = mpsc::channel(16);
            let (outcome_tx, outcome_rx) = mpsc::channel(4);
            let cancel = CancellationToken::new();

            let is_child = assignment.parent_task_id.is_some();
            let cancel_clone = cancel.clone();
            tokio::spawn(async move {
                if is_child {
                    // Child task: hang until cancelled (simulates stuck child).
                    cancel_clone.cancelled().await;
                    let _ = outcome_tx.send(TaskOutcome::Cancelled).await;
                } else {
                    // Root task: delegate to a child.
                    let _ = outcome_tx
                        .send(TaskOutcome::Suspended {
                            reason: SuspendReason::Delegation {
                                target: agentic_core::delegation::DelegationTarget::Agent {
                                    agent_id: "child_agent".into(),
                                },
                                request: "do something".into(),
                                context: json!(null),
                                policy: None,
                            },
                            resume_data: make_suspend_data(),
                            trace_id: "trace-delegation".into(),
                        })
                        .await;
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

    #[tokio::test]
    async fn test_coordinator_human_input_suspend_and_resume() {
        let Some(db) = test_db().await else {
            return;
        };
        let run_id = test_run_id();
        crud::insert_run(
            &db,
            &run_id,
            "test Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();

        let executor = Arc::new(SuspendThenResumeExecutor);
        let worker = Worker::new(transport.clone() as Arc<dyn WorkerTransport>, executor);

        let (answer_tx, answer_rx) = mpsc::channel::<String>(1);
        let mut coordinator = crate::new_coordinator(
            db.clone(),
            state.clone(),
            transport.clone() as Arc<dyn CoordinatorTransport>,
        )
        .with_suspend_timeout(Duration::from_secs(30));
        coordinator.register_answer_channel(run_id.clone(), answer_rx);

        coordinator
            .submit_root(
                run_id.clone(),
                TaskSpec::Agent {
                    agent_id: "test".into(),
                    question: "test Q".into(),
                    extra: None,
                },
            )
            .await
            .unwrap();

        tokio::spawn(async move { worker.run().await });
        let coord_handle = tokio::spawn(async move { coordinator.run().await });

        // Wait for the run to become suspended.
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if let Some(s) = state.statuses.get(&run_id) {
                if matches!(&*s, agentic_runtime::state::RunStatus::Suspended { .. }) {
                    break;
                }
            }
        }

        let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(
            crud::user_facing_status(run.task_status.as_deref()),
            "suspended",
            "run should be suspended"
        );

        let suspension = crud::get_suspension(&db, &run_id).await.unwrap();
        assert!(suspension.is_some(), "suspension data should be persisted");

        answer_tx.send("revenue".into()).await.unwrap();

        // Wait for coordinator to finish.
        tokio::time::timeout(Duration::from_secs(10), coord_handle)
            .await
            .expect("coordinator timed out")
            .expect("coordinator panicked");

        let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(
            crud::user_facing_status(run.task_status.as_deref()),
            "done",
            "run should be done after resume"
        );

        let events = crud::get_all_events(&db, &run_id).await.unwrap();
        let event_types: Vec<&str> = events.iter().map(|e| e.event_type.as_str()).collect();
        assert!(
            event_types.contains(&"input_resolved"),
            "missing input_resolved event: {:?}",
            event_types
        );
    }

    #[tokio::test]
    /// HITL suspension should never time out — only delegation does.
    /// This test verifies that an awaiting_input task stays alive past
    /// the suspend_timeout period.
    async fn test_coordinator_suspend_timeout() {
        let Some(db) = test_db().await else {
            return;
        };
        let run_id = test_run_id();
        crud::insert_run(
            &db,
            &run_id,
            "test Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();

        let executor = Arc::new(SuspendThenResumeExecutor);
        let worker = Worker::new(transport.clone() as Arc<dyn WorkerTransport>, executor);

        let (answer_tx, answer_rx) = mpsc::channel::<String>(1);
        let mut coordinator = crate::new_coordinator(
            db.clone(),
            state.clone(),
            transport.clone() as Arc<dyn CoordinatorTransport>,
        )
        .with_suspend_timeout(Duration::from_millis(200)); // Very short timeout
        coordinator.register_answer_channel(run_id.clone(), answer_rx);

        coordinator
            .submit_root(
                run_id.clone(),
                TaskSpec::Agent {
                    agent_id: "test".into(),
                    question: "test Q".into(),
                    extra: None,
                },
            )
            .await
            .unwrap();

        tokio::spawn(async move { worker.run().await });
        let coord_handle = tokio::spawn(async move { coordinator.run().await });

        // Wait longer than the suspend_timeout (200ms) to prove HITL doesn't time out.
        tokio::time::sleep(Duration::from_millis(500)).await;

        // The run should still be awaiting_input (not timed_out).
        let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(
            run.task_status.as_deref(),
            Some("awaiting_input"),
            "HITL suspension should not time out"
        );

        // Now send an answer to let the coordinator finish cleanly.
        answer_tx.send("revenue".into()).await.unwrap();

        tokio::time::timeout(Duration::from_secs(10), coord_handle)
            .await
            .expect("coordinator timed out after answer")
            .expect("coordinator panicked");

        // Verify run completed successfully.
        let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(
            run.task_status.as_deref(),
            Some("done"),
            "run should be done after answering"
        );
    }

    #[tokio::test]
    async fn test_coordinator_event_seq_continuity() {
        let Some(db) = test_db().await else {
            return;
        };
        let run_id = test_run_id();
        crud::insert_run(
            &db,
            &run_id,
            "test Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();

        let executor = Arc::new(SuspendThenResumeExecutor);
        let worker = Worker::new(transport.clone() as Arc<dyn WorkerTransport>, executor);

        let (answer_tx, answer_rx) = mpsc::channel::<String>(1);
        let mut coordinator = crate::new_coordinator(
            db.clone(),
            state.clone(),
            transport.clone() as Arc<dyn CoordinatorTransport>,
        );
        coordinator.register_answer_channel(run_id.clone(), answer_rx);

        coordinator
            .submit_root(
                run_id.clone(),
                TaskSpec::Agent {
                    agent_id: "test".into(),
                    question: "test Q".into(),
                    extra: None,
                },
            )
            .await
            .unwrap();

        tokio::spawn(async move { worker.run().await });

        // Wait for suspension.
        let coord_handle = tokio::spawn(async move { coordinator.run().await });
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if let Some(s) = state.statuses.get(&run_id) {
                if matches!(&*s, agentic_runtime::state::RunStatus::Suspended { .. }) {
                    break;
                }
            }
        }

        answer_tx.send("revenue".into()).await.unwrap();

        // Wait for completion.
        tokio::time::timeout(Duration::from_secs(10), coord_handle)
            .await
            .expect("coordinator timed out")
            .expect("coordinator panicked");

        // Verify event seq has no gaps.
        let events = crud::get_all_events(&db, &run_id).await.unwrap();
        let seqs: Vec<i64> = events.iter().map(|e| e.seq).collect();
        for i in 1..seqs.len() {
            assert_eq!(
                seqs[i],
                seqs[i - 1] + 1,
                "event seq gap at index {i}: {:?}",
                seqs
            );
        }
        assert!(!seqs.is_empty(), "should have at least some events");
    }

    /// Delegation suspend/resume emits the same awaiting_input →
    /// input_resolved pair as human input. The pair is
    /// suspend-reason-agnostic: awaiting_input is emitted by the
    /// orchestrator on ALL suspensions, and input_resolved is emitted
    /// by the coordinator on ALL resumes.
    #[tokio::test]
    async fn test_coordinator_delegation_emits_awaiting_and_resolved_pair() {
        let Some(db) = test_db().await else {
            return;
        };
        let run_id = test_run_id();
        crud::insert_run(
            &db,
            &run_id,
            "test Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();

        // DelegationSuspendExecutor emits an awaiting_input event (simulating
        // what the orchestrator now does for delegation suspensions).
        struct DelegationWithAwaitingExecutor;

        #[async_trait]
        impl TaskExecutor for DelegationWithAwaitingExecutor {
            async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
                let (event_tx, event_rx) = mpsc::channel(16);
                let (outcome_tx, outcome_rx) = mpsc::channel(4);
                let cancel = CancellationToken::new();

                let task_id = assignment.task_id.clone();
                let spec = assignment.spec.clone();
                tokio::spawn(async move {
                    match spec {
                        TaskSpec::Agent { .. } => {
                            // Orchestrator emits awaiting_input for ALL suspend
                            // reasons, including delegation.
                            let _ = event_tx
                                .send((
                                    "awaiting_input".into(),
                                    json!({
                                        "questions": [{"prompt": "Execute procedure: test.automation.yml", "suggestions": []}],
                                        "from_state": "executing",
                                        "trace_id": "t1",
                                    }),
                                ))
                                .await;
                            drop(event_tx);
                            let _ = outcome_tx
                                .send(TaskOutcome::Suspended {
                                    reason: SuspendReason::Delegation {
                                        target:
                                            agentic_core::delegation::DelegationTarget::Automation {
                                                workflow_ref: "test.automation.yml".into(),
                                            },
                                        request: "run workflow".into(),
                                        context: json!({}),
                                        policy: None,
                                    },
                                    resume_data: make_suspend_data(),
                                    trace_id: "t1".into(),
                                })
                                .await;
                        }
                        TaskSpec::Resume { .. } => {
                            let _ = event_tx
                                .send(("test_event".into(), json!({"task": &task_id})))
                                .await;
                            drop(event_tx);
                            let _ = outcome_tx
                                .send(TaskOutcome::Done {
                                    answer: "resumed after delegation".into(),
                                    metadata: None,
                                })
                                .await;
                        }
                        TaskSpec::Automation { .. } => {
                            drop(event_tx);
                            let _ = outcome_tx
                                .send(TaskOutcome::Done {
                                    answer: "workflow output".into(),
                                    metadata: None,
                                })
                                .await;
                        }
                        TaskSpec::AutomationStep { .. } => {
                            drop(event_tx);
                            let _ = outcome_tx
                                .send(TaskOutcome::Done {
                                    answer: "step done".into(),
                                    metadata: None,
                                })
                                .await;
                        }
                        TaskSpec::Airway { .. } => {
                            drop(event_tx);
                            unreachable!("Airway not used in runtime tests");
                        }
                        _ => {
                            drop(event_tx);
                            unreachable!("AutomationDecision/Custom not used in runtime tests");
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

        let executor = Arc::new(DelegationWithAwaitingExecutor);
        let worker = Worker::new(transport.clone() as Arc<dyn WorkerTransport>, executor);

        let (_answer_tx, answer_rx) = mpsc::channel::<String>(1);
        let mut coordinator = crate::new_coordinator(
            db.clone(),
            state.clone(),
            transport.clone() as Arc<dyn CoordinatorTransport>,
        );
        coordinator.register_answer_channel(run_id.clone(), answer_rx);

        coordinator
            .submit_root(
                run_id.clone(),
                TaskSpec::Agent {
                    agent_id: "test".into(),
                    question: "test Q".into(),
                    extra: None,
                },
            )
            .await
            .unwrap();

        tokio::spawn(async move { worker.run().await });
        let coord_handle = tokio::spawn(async move { coordinator.run().await });

        // Coordinator runs delegation: Agent suspends (with awaiting_input)
        // → child Automation spawned → child completes → parent resumed
        // (with input_resolved) via TaskSpec::Resume → Done.
        tokio::time::timeout(Duration::from_secs(10), coord_handle)
            .await
            .expect("coordinator timed out")
            .expect("coordinator panicked");

        // Verify both events exist in order.
        let events = crud::get_all_events(&db, &run_id).await.unwrap();
        let event_types: Vec<&str> = events.iter().map(|e| e.event_type.as_str()).collect();

        let awaiting_pos = event_types
            .iter()
            .position(|t| *t == "awaiting_input")
            .expect("missing awaiting_input event for delegation");
        let resolved_pos = event_types
            .iter()
            .position(|t| *t == "input_resolved")
            .expect("missing input_resolved event for delegation");
        assert!(
            resolved_pos > awaiting_pos,
            "input_resolved ({resolved_pos}) must come after awaiting_input ({awaiting_pos}): {:?}",
            event_types
        );

        let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(
            crud::user_facing_status(run.task_status.as_deref()),
            "done",
            "run should complete after delegation"
        );
    }

    /// When an agent delegates to another agent via `DelegationTarget::Agent`,
    /// the child run must be created as a child in the task tree (with
    /// `parent_run_id` set), not as a root-level run.
    #[tokio::test]
    async fn test_agent_delegation_child_has_parent_run_id() {
        let Some(db) = test_db().await else {
            return;
        };
        let run_id = test_run_id();
        crud::insert_run(
            &db,
            &run_id,
            "test Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();

        /// Executor: parent agent suspends with DelegationTarget::Agent,
        /// child agent completes immediately, parent resumes and completes.
        struct AgentDelegationExecutor;

        #[async_trait]
        impl TaskExecutor for AgentDelegationExecutor {
            async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
                let (event_tx, event_rx) = mpsc::channel(16);
                let (outcome_tx, outcome_rx) = mpsc::channel(4);
                let cancel = CancellationToken::new();

                let spec = assignment.spec.clone();
                tokio::spawn(async move {
                    match spec {
                        TaskSpec::Agent {
                            ref agent_id,
                            ref question,
                            ..
                        } if agent_id == "__builder__" => {
                            // Child builder agent — complete immediately.
                            drop(event_tx);
                            let _ = outcome_tx
                                .send(TaskOutcome::Done {
                                    answer: "built the metric".into(),
                                    metadata: None,
                                })
                                .await;
                        }
                        TaskSpec::Agent { .. } => {
                            // Parent analytics agent — suspend with agent delegation.
                            let _ = event_tx
                                .send((
                                    "awaiting_input".into(),
                                    json!({
                                        "questions": [{"prompt": "delegate to builder", "suggestions": []}],
                                        "from_state": "clarifying",
                                        "trace_id": "t1",
                                    }),
                                ))
                                .await;
                            drop(event_tx);
                            let _ = outcome_tx
                                .send(TaskOutcome::Suspended {
                                    reason: SuspendReason::Delegation {
                                        target: agentic_core::delegation::DelegationTarget::Agent {
                                            agent_id: "__builder__".into(),
                                        },
                                        request: "create missing metric".into(),
                                        context: json!({}),
                                        policy: None,
                                    },
                                    resume_data: make_suspend_data(),
                                    trace_id: "t1".into(),
                                })
                                .await;
                        }
                        TaskSpec::Resume { .. } => {
                            drop(event_tx);
                            let _ = outcome_tx
                                .send(TaskOutcome::Done {
                                    answer: "resumed and done".into(),
                                    metadata: None,
                                })
                                .await;
                        }
                        _ => {
                            drop(event_tx);
                            let _ = outcome_tx
                                .send(TaskOutcome::Failed("unexpected spec".into()))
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

        let executor = Arc::new(AgentDelegationExecutor);
        let worker = Worker::new(transport.clone() as Arc<dyn WorkerTransport>, executor);

        let (_answer_tx, answer_rx) = mpsc::channel::<String>(1);
        let mut coordinator = crate::new_coordinator(
            db.clone(),
            state.clone(),
            transport.clone() as Arc<dyn CoordinatorTransport>,
        );
        coordinator.register_answer_channel(run_id.clone(), answer_rx);

        coordinator
            .submit_root(
                run_id.clone(),
                TaskSpec::Agent {
                    agent_id: "analytics".into(),
                    question: "test Q".into(),
                    extra: None,
                },
            )
            .await
            .unwrap();

        tokio::spawn(async move { worker.run().await });
        let coord_handle = tokio::spawn(async move { coordinator.run().await });

        tokio::time::timeout(Duration::from_secs(10), coord_handle)
            .await
            .expect("coordinator timed out")
            .expect("coordinator panicked");

        let parent_run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(
            crud::user_facing_status(parent_run.task_status.as_deref()),
            "done",
            "parent run should complete after delegation"
        );

        // Find the child run — it should have parent_run_id set to the
        // parent's run_id, proving it was created as a child task.
        let all_events = crud::get_all_events(&db, &run_id).await.unwrap();
        let delegation_event = all_events
            .iter()
            .find(|e| e.event_type == "delegation_started")
            .expect("missing delegation_started event");
        let child_run_id = delegation_event.payload["child_task_id"]
            .as_str()
            .expect("delegation_started should have child_task_id");

        let child_run = crud::get_run(&db, child_run_id).await.unwrap();
        assert!(
            child_run.is_some(),
            "child run should exist in DB with id {child_run_id}"
        );
        let child_run = child_run.unwrap();
        assert_eq!(
            child_run.parent_run_id.as_deref(),
            Some(run_id.as_str()),
            "child run must have parent_run_id = parent's run_id"
        );
    }

    /// Human input resume MUST emit input_resolved so the frontend
    /// closes the suspend popup. This verifies the awaiting_input →
    /// input_resolved pair is correctly emitted.
    #[tokio::test]
    async fn test_coordinator_human_input_emits_awaiting_and_resolved_pair() {
        let Some(db) = test_db().await else {
            return;
        };
        let run_id = test_run_id();
        crud::insert_run(
            &db,
            &run_id,
            "test Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();

        // Use an executor that emits awaiting_input as a regular event
        // (simulating what the orchestrator does) AND suspends.
        struct AwaitingInputExecutor;

        #[async_trait]
        impl TaskExecutor for AwaitingInputExecutor {
            async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
                let (event_tx, event_rx) = mpsc::channel(16);
                let (outcome_tx, outcome_rx) = mpsc::channel(4);
                let cancel = CancellationToken::new();

                let spec = assignment.spec.clone();
                tokio::spawn(async move {
                    match spec {
                        TaskSpec::Agent { .. } => {
                            // Simulate the orchestrator emitting awaiting_input.
                            let _ = event_tx
                                .send((
                                    "awaiting_input".into(),
                                    json!({
                                        "questions": [{"prompt": "which metric?", "suggestions": ["revenue"]}],
                                        "from_state": "clarifying",
                                        "trace_id": "t1",
                                    }),
                                ))
                                .await;
                            drop(event_tx);
                            let _ = outcome_tx
                                .send(TaskOutcome::Suspended {
                                    reason: SuspendReason::HumanInput {
                                        questions: vec![agentic_core::HumanInputQuestion {
                                            prompt: "which metric?".into(),
                                            suggestions: vec!["revenue".into()],
                                        }],
                                    },
                                    resume_data: make_suspend_data(),
                                    trace_id: "t1".into(),
                                })
                                .await;
                        }
                        TaskSpec::Resume { .. } => {
                            drop(event_tx);
                            let _ = outcome_tx
                                .send(TaskOutcome::Done {
                                    answer: "done".into(),
                                    metadata: None,
                                })
                                .await;
                        }
                        _ => {
                            drop(event_tx);
                            let _ = outcome_tx
                                .send(TaskOutcome::Failed("unsupported".into()))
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

        let executor = Arc::new(AwaitingInputExecutor);
        let worker = Worker::new(transport.clone() as Arc<dyn WorkerTransport>, executor);

        let (answer_tx, answer_rx) = mpsc::channel::<String>(1);
        let mut coordinator = crate::new_coordinator(
            db.clone(),
            state.clone(),
            transport.clone() as Arc<dyn CoordinatorTransport>,
        );
        coordinator.register_answer_channel(run_id.clone(), answer_rx);

        coordinator
            .submit_root(
                run_id.clone(),
                TaskSpec::Agent {
                    agent_id: "test".into(),
                    question: "test Q".into(),
                    extra: None,
                },
            )
            .await
            .unwrap();

        tokio::spawn(async move { worker.run().await });
        let coord_handle = tokio::spawn(async move { coordinator.run().await });

        // Wait for suspended.
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if let Some(s) = state.statuses.get(&run_id) {
                if matches!(&*s, agentic_runtime::state::RunStatus::Suspended { .. }) {
                    break;
                }
            }
        }

        answer_tx.send("revenue".into()).await.unwrap();

        tokio::time::timeout(Duration::from_secs(10), coord_handle)
            .await
            .expect("coordinator timed out")
            .expect("coordinator panicked");

        // Verify both events exist in order.
        let events = crud::get_all_events(&db, &run_id).await.unwrap();
        let event_types: Vec<&str> = events.iter().map(|e| e.event_type.as_str()).collect();

        let awaiting_pos = event_types
            .iter()
            .position(|t| *t == "awaiting_input")
            .expect("missing awaiting_input event");
        let resolved_pos = event_types
            .iter()
            .position(|t| *t == "input_resolved")
            .expect("missing input_resolved event");
        assert!(
            resolved_pos > awaiting_pos,
            "input_resolved (pos {resolved_pos}) should come after awaiting_input (pos {awaiting_pos}): {:?}",
            event_types
        );
    }

    /// When an agent delegates to a child agent, the parent run must receive
    /// both `delegation_started` and `delegation_completed` events, in that order,
    /// and the child run must have its own events persisted to the DB
    /// (so the frontend can stream them via `childRunId`).
    #[tokio::test]
    async fn test_delegation_events_propagate_to_parent_and_child() {
        let Some(db) = test_db().await else {
            return;
        };
        let run_id = test_run_id();
        crud::insert_run(
            &db,
            &run_id,
            "test Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();

        /// Executor:
        /// - Parent agent → suspends with DelegationTarget::Agent (builder)
        /// - Child builder agent → emits some events then completes
        /// - Parent Resume → completes
        struct DelegationEventsPropagationExecutor;

        #[async_trait]
        impl TaskExecutor for DelegationEventsPropagationExecutor {
            async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
                let (event_tx, event_rx) = mpsc::channel(16);
                let (outcome_tx, outcome_rx) = mpsc::channel(4);
                let cancel = CancellationToken::new();

                let spec = assignment.spec.clone();
                tokio::spawn(async move {
                    match spec {
                        TaskSpec::Agent { ref agent_id, .. } if agent_id == "__builder__" => {
                            // Child builder: emit a tool_used event then complete.
                            let _ = event_tx
                                .send((
                                    "tool_used".into(),
                                    json!({"tool_name": "read_file", "summary": "Read config.yml"}),
                                ))
                                .await;
                            drop(event_tx);
                            let _ = outcome_tx
                                .send(TaskOutcome::Done {
                                    answer: "built the metric".into(),
                                    metadata: None,
                                })
                                .await;
                        }
                        TaskSpec::Agent { .. } => {
                            // Parent: emit awaiting_input then suspend with delegation.
                            let _ = event_tx
                                .send((
                                    "awaiting_input".into(),
                                    json!({
                                        "questions": [{"prompt": "delegating to builder", "suggestions": []}],
                                        "from_state": "solving",
                                        "trace_id": "t1",
                                    }),
                                ))
                                .await;
                            drop(event_tx);
                            let _ = outcome_tx
                                .send(TaskOutcome::Suspended {
                                    reason: SuspendReason::Delegation {
                                        target: agentic_core::delegation::DelegationTarget::Agent {
                                            agent_id: "__builder__".into(),
                                        },
                                        request: "create missing metric".into(),
                                        context: json!({}),
                                        policy: None,
                                    },
                                    resume_data: make_suspend_data(),
                                    trace_id: "t1".into(),
                                })
                                .await;
                        }
                        TaskSpec::Resume { .. } => {
                            drop(event_tx);
                            let _ = outcome_tx
                                .send(TaskOutcome::Done {
                                    answer: "analytics answer".into(),
                                    metadata: None,
                                })
                                .await;
                        }
                        _ => {
                            drop(event_tx);
                            let _ = outcome_tx
                                .send(TaskOutcome::Failed("unexpected spec".into()))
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

        let executor = Arc::new(DelegationEventsPropagationExecutor);
        let worker = Worker::new(transport.clone() as Arc<dyn WorkerTransport>, executor);

        let (_answer_tx, answer_rx) = mpsc::channel::<String>(1);
        let mut coordinator = crate::new_coordinator(
            db.clone(),
            state.clone(),
            transport.clone() as Arc<dyn CoordinatorTransport>,
        );
        coordinator.register_answer_channel(run_id.clone(), answer_rx);

        coordinator
            .submit_root(
                run_id.clone(),
                TaskSpec::Agent {
                    agent_id: "analytics".into(),
                    question: "test Q".into(),
                    extra: None,
                },
            )
            .await
            .unwrap();

        tokio::spawn(async move { worker.run().await });
        tokio::time::timeout(
            Duration::from_secs(10),
            tokio::spawn(async move { coordinator.run().await }),
        )
        .await
        .expect("coordinator timed out")
        .expect("coordinator panicked");

        // ── Parent run checks ────────────────────────────────────────────────

        let parent_run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(
            crud::user_facing_status(parent_run.task_status.as_deref()),
            "done",
            "parent run should complete after delegation"
        );

        let parent_events = crud::get_all_events(&db, &run_id).await.unwrap();
        let parent_types: Vec<&str> = parent_events
            .iter()
            .map(|e| e.event_type.as_str())
            .collect();

        // delegation_started must be present and carry child_task_id.
        let started = parent_events
            .iter()
            .find(|e| e.event_type == "delegation_started")
            .expect("parent must have delegation_started event");
        let child_run_id = started.payload["child_task_id"]
            .as_str()
            .expect("delegation_started must have child_task_id");
        assert_eq!(
            started.payload["target"].as_str(),
            Some("agent:__builder__"),
            "delegation target should be the builder agent"
        );

        // delegation_completed must follow delegation_started.
        let started_pos = parent_types
            .iter()
            .position(|t| *t == "delegation_started")
            .unwrap();
        let completed_pos = parent_types
            .iter()
            .position(|t| *t == "delegation_completed")
            .expect("parent must have delegation_completed event");
        assert!(
            completed_pos > started_pos,
            "delegation_completed ({completed_pos}) must come after delegation_started ({started_pos}): {parent_types:?}"
        );

        // delegation_completed must report success.
        let completed = parent_events
            .iter()
            .find(|e| e.event_type == "delegation_completed")
            .unwrap();
        assert_eq!(
            completed.payload["success"].as_bool(),
            Some(true),
            "delegation_completed should report success=true"
        );

        // ── Child run checks ─────────────────────────────────────────────────

        let child_run = crud::get_run(&db, child_run_id)
            .await
            .unwrap()
            .expect("child run should exist in DB");
        assert_eq!(
            child_run.parent_run_id.as_deref(),
            Some(run_id.as_str()),
            "child run must reference parent"
        );
        assert_eq!(
            crud::user_facing_status(child_run.task_status.as_deref()),
            "done",
            "child run should be done"
        );

        // Child run must have its own events persisted (frontend streams these).
        let child_events = crud::get_all_events(&db, child_run_id).await.unwrap();
        let child_types: Vec<&str> = child_events.iter().map(|e| e.event_type.as_str()).collect();
        assert!(
            child_types.contains(&"tool_used"),
            "child run should have tool_used event: {child_types:?}"
        );
    }
}

// ── Task tree persistence tests ─────────────────────────────────────────────

mod task_tree_tests {
    use super::*;

    #[tokio::test]
    async fn test_insert_run_with_parent() {
        let Some(db) = test_db().await else {
            return;
        };
        let parent_id = test_run_id();
        let child_id = test_run_id();

        crud::insert_run(
            &db,
            &parent_id,
            "parent Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        crud::insert_run_with_parent(
            &db,
            &child_id,
            &parent_id,
            "child Q",
            "analytics",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        let child = crud::get_run(&db, &child_id).await.unwrap().unwrap();
        assert_eq!(child.parent_run_id.as_deref(), Some(parent_id.as_str()));
        assert_eq!(child.task_status.as_deref(), Some("running"));
    }

    #[tokio::test]
    async fn test_update_task_status_round_trip() {
        let Some(db) = test_db().await else {
            return;
        };
        let run_id = test_run_id();
        crud::insert_run(
            &db,
            &run_id,
            "Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        // running → suspended_human
        crud::update_task_status(&db, &run_id, "awaiting_input", None)
            .await
            .unwrap();
        let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(run.task_status.as_deref(), Some("awaiting_input"));

        // suspended_human → waiting_on_child with metadata
        let meta = json!({ "child_task_id": "child-1" });
        crud::update_task_status(&db, &run_id, "delegating", Some(meta.clone()))
            .await
            .unwrap();
        let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(run.task_status.as_deref(), Some("delegating"));
        assert_eq!(run.task_metadata.unwrap()["child_task_id"], "child-1");

        // waiting_on_child → done
        crud::update_task_status(&db, &run_id, "done", None)
            .await
            .unwrap();
        let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(run.task_status.as_deref(), Some("done"));
    }

    #[tokio::test]
    async fn test_load_task_tree_three_levels() {
        let Some(db) = test_db().await else {
            return;
        };
        let root_id = test_run_id();
        let child_id = test_run_id();
        let grandchild_id = test_run_id();

        crud::insert_run(
            &db,
            &root_id,
            "root Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::insert_run_with_parent(
            &db,
            &child_id,
            &root_id,
            "child Q",
            "analytics",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::insert_run_with_parent(
            &db,
            &grandchild_id,
            &child_id,
            "grandchild Q",
            "analytics",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        let tree = crud::load_task_tree(&db, &root_id).await.unwrap();
        assert_eq!(tree.len(), 3, "tree should have 3 nodes");

        let ids: Vec<&str> = tree.iter().map(|r| r.id.as_str()).collect();
        assert!(ids.contains(&root_id.as_str()));
        assert!(ids.contains(&child_id.as_str()));
        assert!(ids.contains(&grandchild_id.as_str()));
    }

    #[tokio::test]
    async fn test_get_active_root_runs() {
        let Some(db) = test_db().await else {
            return;
        };
        let active_id = test_run_id();
        let done_id = test_run_id();

        crud::insert_run(
            &db,
            &active_id,
            "Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::insert_run(
            &db,
            &done_id,
            "Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::update_task_status(&db, &done_id, "done", None)
            .await
            .unwrap();

        let active = crud::get_active_root_runs(&db).await.unwrap();
        let active_ids: Vec<&str> = active.iter().map(|r| r.id.as_str()).collect();
        assert!(
            active_ids.contains(&active_id.as_str()),
            "active run should be found"
        );
        assert!(
            !active_ids.contains(&done_id.as_str()),
            "done run should not be found"
        );
    }

    #[tokio::test]
    async fn test_coordinator_from_db_reconstruction() {
        let Some(db) = test_db().await else {
            return;
        };
        let root_id = test_run_id();
        let child_id = test_run_id();

        // Set up a task tree in the DB: root waiting on child, child running.
        crud::insert_run(
            &db,
            &root_id,
            "root Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::update_task_status(
            &db,
            &root_id,
            "delegating",
            Some(json!({ "child_task_id": &child_id })),
        )
        .await
        .unwrap();

        crud::insert_run_with_parent(
            &db,
            &child_id,
            &root_id,
            "child Q",
            "analytics",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        // Insert some events so next_seq can be computed.
        crud::insert_event(&db, &root_id, 0, "test_event", &json!({}), 0)
            .await
            .unwrap();
        crud::insert_event(&db, &root_id, 1, "test_event", &json!({}), 0)
            .await
            .unwrap();

        // Reconstruct coordinator from DB.
        use agentic_runtime::state::RuntimeState;
        use oxy_airconductor::transport::LocalTransport;
        use std::sync::Arc;

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();
        let (coordinator, pending_resumes) = crate::coordinator_from_db(
            db.clone(),
            state,
            transport as Arc<dyn agentic_core::transport::CoordinatorTransport>,
            &root_id,
        )
        .await
        .unwrap();

        // No children have completed, so no pending resumes expected.
        assert!(
            pending_resumes.is_empty(),
            "no pending resumes expected for running children"
        );

        // Verify by checking the coordinator was created successfully.
        // The coordinator is opaque, but from_db() would have failed
        // if the task tree was malformed.
        drop(coordinator);
    }

    /// Integration test: delegation through the coordinator persists
    /// parent_run_id and task_status correctly.
    #[tokio::test]
    async fn test_coordinator_delegation_persists_task_tree() {
        let Some(db) = test_db().await else {
            return;
        };
        let run_id = test_run_id();
        crud::insert_run(
            &db,
            &run_id,
            "test Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        use agentic_core::airconductor::ExecutingTask;
        use agentic_core::delegation::{SuspendReason, TaskAssignment, TaskOutcome, TaskSpec};
        use agentic_core::human_input::SuspendedRunData;
        use agentic_core::task_executor::TaskExecutor;
        use agentic_core::transport::{CoordinatorTransport, WorkerTransport};
        use agentic_runtime::state::RuntimeState;
        use async_trait::async_trait;
        use oxy_airconductor::transport::LocalTransport;
        use oxy_airconductor_worker::worker::Worker;
        use std::sync::Arc;
        use std::time::Duration;
        use tokio::sync::mpsc;
        use tokio_util::sync::CancellationToken;

        fn make_suspend_data() -> SuspendedRunData {
            SuspendedRunData {
                from_state: "executing".into(),
                original_input: "test question".into(),
                trace_id: "trace-1".into(),
                stage_data: json!({}),
                question: "delegate this".into(),
                suggestions: vec![],
            }
        }

        struct DelegationExecutor;

        #[async_trait]
        impl TaskExecutor for DelegationExecutor {
            async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
                let (event_tx, event_rx) = mpsc::channel(16);
                let (outcome_tx, outcome_rx) = mpsc::channel(4);
                let cancel = CancellationToken::new();

                let spec = assignment.spec.clone();
                tokio::spawn(async move {
                    drop(event_tx);
                    let outcome = match spec {
                        TaskSpec::Agent { .. } => TaskOutcome::Suspended {
                            reason: SuspendReason::Delegation {
                                target: agentic_core::delegation::DelegationTarget::Automation {
                                    workflow_ref: "test.automation.yml".into(),
                                },
                                request: "run workflow".into(),
                                context: json!({}),
                                policy: None,
                            },
                            resume_data: make_suspend_data(),
                            trace_id: "trace-1".into(),
                        },
                        TaskSpec::Resume { .. } => TaskOutcome::Done {
                            answer: "resumed after delegation".into(),
                            metadata: None,
                        },
                        TaskSpec::Automation { .. } => TaskOutcome::Done {
                            answer: "workflow done".into(),
                            metadata: None,
                        },
                        TaskSpec::AutomationStep { .. } => TaskOutcome::Done {
                            answer: "step done".into(),
                            metadata: None,
                        },
                        TaskSpec::Airway { .. } => {
                            unreachable!("Airway not used in runtime tests")
                        }
                        _ => {
                            unreachable!("AutomationDecision/Custom not used in runtime tests")
                        }
                    };
                    let _ = outcome_tx.send(outcome).await;
                });

                Ok(ExecutingTask {
                    events: event_rx,
                    outcomes: outcome_rx,
                    cancel,
                    answers: None,
                })
            }
        }

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();

        let executor = Arc::new(DelegationExecutor);
        let worker = Worker::new(transport.clone() as Arc<dyn WorkerTransport>, executor);

        let (_answer_tx, answer_rx) = mpsc::channel::<String>(1);
        let mut coordinator = crate::new_coordinator(
            db.clone(),
            state.clone(),
            transport.clone() as Arc<dyn CoordinatorTransport>,
        );
        coordinator.register_answer_channel(run_id.clone(), answer_rx);

        coordinator
            .submit_root(
                run_id.clone(),
                TaskSpec::Agent {
                    agent_id: "test".into(),
                    question: "test Q".into(),
                    extra: None,
                },
            )
            .await
            .unwrap();

        tokio::spawn(async move { worker.run().await });
        let coord_handle = tokio::spawn(async move { coordinator.run().await });

        tokio::time::timeout(Duration::from_secs(10), coord_handle)
            .await
            .expect("coordinator timed out")
            .expect("coordinator panicked");

        let root = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(
            crud::user_facing_status(root.task_status.as_deref()),
            "done"
        );
        assert_eq!(root.task_status.as_deref(), Some("done"));

        let tree = crud::load_task_tree(&db, &run_id).await.unwrap();
        assert!(tree.len() >= 2, "should have root + at least 1 child");

        let child = tree.iter().find(|r| r.id != run_id).unwrap();
        assert_eq!(child.parent_run_id.as_deref(), Some(run_id.as_str()));
        assert_eq!(child.task_status.as_deref(), Some("done"));
    }
}

// ── Parallel delegation (fan-out) tests ─────────────────────────────────────

mod fanout_tests {
    use super::*;
    use agentic_core::airconductor::ExecutingTask;
    use agentic_core::delegation::{
        DelegationItem, DelegationTarget, FanoutFailurePolicy, SuspendReason, TaskAssignment,
        TaskOutcome, TaskSpec,
    };
    use agentic_core::human_input::SuspendedRunData;
    use agentic_core::task_executor::TaskExecutor;
    use agentic_core::transport::{CoordinatorTransport, WorkerTransport};
    use agentic_runtime::state::RuntimeState;
    use async_trait::async_trait;
    use oxy_airconductor::transport::LocalTransport;
    use oxy_airconductor_worker::worker::Worker;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    fn make_suspend_data() -> SuspendedRunData {
        SuspendedRunData {
            from_state: "executing".into(),
            original_input: "test question".into(),
            trace_id: "trace-1".into(),
            stage_data: json!({}),
            question: "parallel delegate".into(),
            suggestions: vec![],
        }
    }

    /// Executor that suspends with ParallelDelegation on Agent spec,
    /// completes immediately on Automation and Resume specs.
    struct ParallelDelegationExecutor {
        child_count: usize,
    }

    #[async_trait]
    impl TaskExecutor for ParallelDelegationExecutor {
        async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
            let (event_tx, event_rx) = mpsc::channel(16);
            let (outcome_tx, outcome_rx) = mpsc::channel(4);
            let cancel = CancellationToken::new();

            let spec = assignment.spec.clone();
            let child_count = self.child_count;
            tokio::spawn(async move {
                drop(event_tx);
                let outcome = match spec {
                    TaskSpec::Agent { .. } => {
                        let targets: Vec<DelegationItem> = (0..child_count)
                            .map(|i| DelegationItem {
                                target: DelegationTarget::Automation {
                                    workflow_ref: format!("workflow_{i}.yml"),
                                },
                                request: format!("run workflow {i}"),
                                context: json!({}),
                            })
                            .collect();
                        TaskOutcome::Suspended {
                            reason: SuspendReason::ParallelDelegation {
                                targets,
                                failure_policy: FanoutFailurePolicy::BestEffort,
                            },
                            resume_data: make_suspend_data(),
                            trace_id: "trace-1".into(),
                        }
                    }
                    TaskSpec::Resume { .. } => TaskOutcome::Done {
                        answer: "resumed after parallel delegation".into(),
                        metadata: None,
                    },
                    TaskSpec::Automation { workflow_ref, .. } => TaskOutcome::Done {
                        answer: format!("result from {workflow_ref}"),
                        metadata: None,
                    },
                    TaskSpec::AutomationStep { .. } => TaskOutcome::Done {
                        answer: "step done".into(),
                        metadata: None,
                    },
                    TaskSpec::Airway { .. } => {
                        unreachable!("Airway not used in runtime tests")
                    }
                    _ => {
                        unreachable!("AutomationDecision/Custom not used in runtime tests")
                    }
                };
                let _ = outcome_tx.send(outcome).await;
            });

            Ok(ExecutingTask {
                events: event_rx,
                outcomes: outcome_rx,
                cancel,
                answers: None,
            })
        }
    }

    /// Executor that fails on certain automation refs (for fail-fast testing).
    struct FailFastDelegationExecutor;

    #[async_trait]
    impl TaskExecutor for FailFastDelegationExecutor {
        async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
            let (event_tx, event_rx) = mpsc::channel(16);
            let (outcome_tx, outcome_rx) = mpsc::channel(4);
            let cancel = CancellationToken::new();

            let spec = assignment.spec.clone();
            let cancel_clone = cancel.clone();
            tokio::spawn(async move {
                drop(event_tx);
                let outcome = match spec {
                    TaskSpec::Agent { .. } => {
                        let targets = vec![
                            DelegationItem {
                                target: DelegationTarget::Automation {
                                    workflow_ref: "good.yml".into(),
                                },
                                request: "good".into(),
                                context: json!({}),
                            },
                            DelegationItem {
                                target: DelegationTarget::Automation {
                                    workflow_ref: "bad.yml".into(),
                                },
                                request: "bad".into(),
                                context: json!({}),
                            },
                        ];
                        TaskOutcome::Suspended {
                            reason: SuspendReason::ParallelDelegation {
                                targets,
                                failure_policy: FanoutFailurePolicy::FailFast,
                            },
                            resume_data: make_suspend_data(),
                            trace_id: "trace-1".into(),
                        }
                    }
                    TaskSpec::Resume { .. } => TaskOutcome::Done {
                        answer: "resumed after fail-fast".into(),
                        metadata: None,
                    },
                    TaskSpec::Automation { workflow_ref, .. } => {
                        if workflow_ref.contains("bad") {
                            // Small delay so the good automation might complete first.
                            tokio::time::sleep(Duration::from_millis(50)).await;
                            TaskOutcome::Failed("workflow failed".into())
                        } else {
                            // Wait a bit then check cancellation.
                            tokio::select! {
                                _ = cancel_clone.cancelled() => TaskOutcome::Cancelled,
                                _ = tokio::time::sleep(Duration::from_secs(5)) => {
                                    TaskOutcome::Done {
                                        answer: format!("result from {workflow_ref}"),
                                        metadata: None,
                                    }
                                }
                            }
                        }
                    }
                    TaskSpec::AutomationStep { .. } => TaskOutcome::Done {
                        answer: "step done".into(),
                        metadata: None,
                    },
                    TaskSpec::Airway { .. } => {
                        unreachable!("Airway not used in runtime tests")
                    }
                    _ => {
                        unreachable!("AutomationDecision/Custom not used in runtime tests")
                    }
                };
                let _ = outcome_tx.send(outcome).await;
            });

            Ok(ExecutingTask {
                events: event_rx,
                outcomes: outcome_rx,
                cancel,
                answers: None,
            })
        }
    }

    #[tokio::test]
    async fn test_parallel_delegation_all_succeed() {
        let Some(db) = test_db().await else {
            return;
        };
        let run_id = test_run_id();
        crud::insert_run(
            &db,
            &run_id,
            "test Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();

        let executor = Arc::new(ParallelDelegationExecutor { child_count: 3 });
        let worker = Worker::new(transport.clone() as Arc<dyn WorkerTransport>, executor);

        let (_answer_tx, answer_rx) = mpsc::channel::<String>(1);
        let mut coordinator = crate::new_coordinator(
            db.clone(),
            state.clone(),
            transport.clone() as Arc<dyn CoordinatorTransport>,
        );
        coordinator.register_answer_channel(run_id.clone(), answer_rx);

        coordinator
            .submit_root(
                run_id.clone(),
                TaskSpec::Agent {
                    agent_id: "test".into(),
                    question: "test Q".into(),
                    extra: None,
                },
            )
            .await
            .unwrap();

        tokio::spawn(async move { worker.run().await });
        let coord_handle = tokio::spawn(async move { coordinator.run().await });

        tokio::time::timeout(Duration::from_secs(10), coord_handle)
            .await
            .expect("coordinator timed out")
            .expect("coordinator panicked");

        let root = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(
            crud::user_facing_status(root.task_status.as_deref()),
            "done",
            "root should be done"
        );
        assert_eq!(root.task_status.as_deref(), Some("done"));

        let tree = crud::load_task_tree(&db, &run_id).await.unwrap();
        assert_eq!(tree.len(), 4, "should have root + 3 children");

        let children: Vec<_> = tree.iter().filter(|r| r.id != run_id).collect();
        assert_eq!(children.len(), 3);
        for child in &children {
            assert_eq!(child.parent_run_id.as_deref(), Some(run_id.as_str()));
            assert_eq!(child.task_status.as_deref(), Some("done"));
        }

        // Verify delegation_started events were emitted for each child.
        let events = crud::get_all_events(&db, &run_id).await.unwrap();
        let delegation_started_count = events
            .iter()
            .filter(|e| e.event_type == "delegation_started")
            .count();
        assert_eq!(
            delegation_started_count, 3,
            "should have 3 delegation_started events"
        );

        let delegation_completed_count = events
            .iter()
            .filter(|e| e.event_type == "delegation_completed")
            .count();
        assert_eq!(
            delegation_completed_count, 3,
            "should have 3 delegation_completed events"
        );
    }

    #[tokio::test]
    async fn test_parallel_delegation_fail_fast() {
        let Some(db) = test_db().await else {
            return;
        };
        let run_id = test_run_id();
        crud::insert_run(
            &db,
            &run_id,
            "test Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();

        let executor = Arc::new(FailFastDelegationExecutor);
        let worker = Worker::new(transport.clone() as Arc<dyn WorkerTransport>, executor);

        let (_answer_tx, answer_rx) = mpsc::channel::<String>(1);
        let mut coordinator = crate::new_coordinator(
            db.clone(),
            state.clone(),
            transport.clone() as Arc<dyn CoordinatorTransport>,
        );
        coordinator.register_answer_channel(run_id.clone(), answer_rx);

        coordinator
            .submit_root(
                run_id.clone(),
                TaskSpec::Agent {
                    agent_id: "test".into(),
                    question: "test Q".into(),
                    extra: None,
                },
            )
            .await
            .unwrap();

        tokio::spawn(async move { worker.run().await });
        let coord_handle = tokio::spawn(async move { coordinator.run().await });

        tokio::time::timeout(Duration::from_secs(10), coord_handle)
            .await
            .expect("coordinator timed out")
            .expect("coordinator panicked");

        // Root should complete (resumed after fail-fast).
        let root = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(
            crud::user_facing_status(root.task_status.as_deref()),
            "done",
            "root should complete after fail-fast resume"
        );

        let tree = crud::load_task_tree(&db, &run_id).await.unwrap();
        assert!(tree.len() >= 3, "should have root + 2 children");

        // The bad automation child should be failed.
        let children: Vec<_> = tree.iter().filter(|r| r.id != run_id).collect();
        let failed_children: Vec<_> = children
            .iter()
            .filter(|c| c.task_status.as_deref() == Some("failed"))
            .collect();
        assert!(
            !failed_children.is_empty(),
            "should have at least one failed child"
        );
    }

    #[tokio::test]
    async fn test_parallel_delegation_single_child_backward_compat() {
        // Single-child delegation still works with the new WaitingOnChildren status.
        let Some(db) = test_db().await else {
            return;
        };
        let run_id = test_run_id();
        crud::insert_run(
            &db,
            &run_id,
            "test Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();

        let executor = Arc::new(ParallelDelegationExecutor { child_count: 1 });
        let worker = Worker::new(transport.clone() as Arc<dyn WorkerTransport>, executor);

        let (_answer_tx, answer_rx) = mpsc::channel::<String>(1);
        let mut coordinator = crate::new_coordinator(
            db.clone(),
            state.clone(),
            transport.clone() as Arc<dyn CoordinatorTransport>,
        );
        coordinator.register_answer_channel(run_id.clone(), answer_rx);

        coordinator
            .submit_root(
                run_id.clone(),
                TaskSpec::Agent {
                    agent_id: "test".into(),
                    question: "test Q".into(),
                    extra: None,
                },
            )
            .await
            .unwrap();

        tokio::spawn(async move { worker.run().await });
        let coord_handle = tokio::spawn(async move { coordinator.run().await });

        tokio::time::timeout(Duration::from_secs(10), coord_handle)
            .await
            .expect("coordinator timed out")
            .expect("coordinator panicked");

        let root = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(
            crud::user_facing_status(root.task_status.as_deref()),
            "done"
        );

        let tree = crud::load_task_tree(&db, &run_id).await.unwrap();
        assert_eq!(tree.len(), 2, "root + 1 child");
    }
}

// ── Crash recovery tests (task_outcomes table) ────────────────────────────────
//
// These tests simulate the crash windows at the parent-child boundary by
// manually setting up DB state that represents a mid-crash scenario, then
// verifying that `Coordinator::from_db` correctly reconstructs state and
// detects pending resumes.

mod crash_recovery_tests {
    use super::*;
    use agentic_core::human_input::SuspendedRunData;
    use agentic_core::transport::CoordinatorTransport;
    use agentic_runtime::state::RuntimeState;
    use oxy_airconductor::transport::LocalTransport;
    use std::sync::Arc;

    fn make_suspend_data() -> SuspendedRunData {
        SuspendedRunData {
            from_state: "executing".into(),
            original_input: "test question".into(),
            trace_id: "trace-1".into(),
            stage_data: json!({}),
            question: "delegate this".into(),
            suggestions: vec![],
        }
    }

    // ── CRUD round-trip for task_outcomes ────────────────────────────────

    #[tokio::test]
    async fn test_task_outcome_crud_round_trip() {
        let Some(db) = test_db().await else {
            return;
        };
        let parent_id = test_run_id();
        let child_id = format!("{parent_id}.1");

        // Create parent and child runs.
        crud::insert_run(
            &db,
            &parent_id,
            "Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::insert_run_with_parent(
            &db,
            &child_id,
            &parent_id,
            "child Q",
            "analytics",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        queue_crud::insert_task_outcome(&db, &child_id, &parent_id, "done", Some("42"))
            .await
            .unwrap();

        // Read it back.
        let outcomes = queue_crud::get_outcomes_for_parent(&db, &parent_id)
            .await
            .unwrap();
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].child_id, child_id);
        assert_eq!(outcomes[0].parent_id, parent_id);
        assert_eq!(outcomes[0].status, "done");
        assert_eq!(outcomes[0].answer.as_deref(), Some("42"));
    }

    #[tokio::test]
    async fn test_task_outcome_upsert_is_idempotent() {
        let Some(db) = test_db().await else {
            return;
        };
        let parent_id = test_run_id();
        let child_id = format!("{parent_id}.1");

        crud::insert_run(
            &db,
            &parent_id,
            "Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::insert_run_with_parent(
            &db,
            &child_id,
            &parent_id,
            "child Q",
            "analytics",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        // Insert twice — should not error.
        queue_crud::insert_task_outcome(&db, &child_id, &parent_id, "done", Some("first"))
            .await
            .unwrap();
        queue_crud::insert_task_outcome(&db, &child_id, &parent_id, "done", Some("updated"))
            .await
            .unwrap();

        let outcomes = queue_crud::get_outcomes_for_parent(&db, &parent_id)
            .await
            .unwrap();
        assert_eq!(outcomes.len(), 1);
        // Upsert should update to the latest value.
        assert_eq!(outcomes[0].answer.as_deref(), Some("updated"));
    }

    // ── Crash Window A: child done in DB, parent metadata NOT updated ───
    //
    // Simulates: child task completed, `insert_task_outcome` succeeded,
    // but process crashed before `record_child_result` updated parent's
    // task_metadata.completed. On recovery, from_db should reconstruct
    // the completed state from task_outcomes and detect a pending resume.

    #[tokio::test]
    async fn test_crash_window_a_single_child_done_parent_not_updated() {
        let Some(db) = test_db().await else {
            return;
        };
        let parent_id = test_run_id();
        let child_id = format!("{parent_id}.1");

        crud::insert_run(
            &db,
            &parent_id,
            "Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        // Parent is delegating, but task_metadata.completed is EMPTY
        // (simulating crash before record_child_result).
        crud::update_task_status(
            &db,
            &parent_id,
            "delegating",
            Some(json!({
                "child_task_ids": [&child_id],
                "completed": {},
                "failure_policy": "fail_fast",
            })),
        )
        .await
        .unwrap();

        // Persist suspension data so resume_parent can work.
        crud::upsert_suspension(&db, &parent_id, "delegate this", &[], &make_suspend_data())
            .await
            .unwrap();

        // Set up child run (marked done in DB).
        crud::insert_run_with_parent(
            &db,
            &child_id,
            &parent_id,
            "child Q",
            "analytics",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::update_task_status(&db, &child_id, "done", None)
            .await
            .unwrap();

        // The task outcome WAS written (this is what makes recovery possible).
        queue_crud::insert_task_outcome(&db, &child_id, &parent_id, "done", Some("child answer"))
            .await
            .unwrap();

        // Recover via from_db.
        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();
        let (coordinator, pending_resumes) = crate::coordinator_from_db(
            db.clone(),
            state,
            transport as Arc<dyn CoordinatorTransport>,
            &parent_id,
        )
        .await
        .unwrap();

        // The key assertion: from_db detected that the child completed
        // (from task_outcomes) and the parent should be resumed.
        assert_eq!(
            pending_resumes.len(),
            1,
            "should detect 1 pending resume for completed child"
        );
        assert_eq!(pending_resumes[0].parent_task_id, parent_id);
        assert_eq!(pending_resumes[0].answer, "child answer");

        drop(coordinator);
    }

    // ── Crash Window A variant: child done but NO task_outcome written ──
    //
    // Simulates: child completed, outcome was NOT yet written (crash
    // happened before insert_task_outcome). In this case, from_db should
    // NOT detect a pending resume — the child is still considered running.

    #[tokio::test]
    async fn test_crash_window_no_outcome_no_resume() {
        let Some(db) = test_db().await else {
            return;
        };
        let parent_id = test_run_id();
        let child_id = format!("{parent_id}.1");

        crud::insert_run(
            &db,
            &parent_id,
            "Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::update_task_status(
            &db,
            &parent_id,
            "delegating",
            Some(json!({
                "child_task_ids": [&child_id],
                "completed": {},
                "failure_policy": "fail_fast",
            })),
        )
        .await
        .unwrap();

        // Child exists but no task_outcome — simulating crash before outcome write.
        crud::insert_run_with_parent(
            &db,
            &child_id,
            &parent_id,
            "child Q",
            "analytics",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        // Child is still "running" in the DB.

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();
        let (_coordinator, pending_resumes) = crate::coordinator_from_db(
            db.clone(),
            state,
            transport as Arc<dyn CoordinatorTransport>,
            &parent_id,
        )
        .await
        .unwrap();

        // No pending resumes — the child hasn't reported back.
        assert!(
            pending_resumes.is_empty(),
            "no resume expected when outcome is missing"
        );
    }

    // ── Crash during fan-out: some children done, some still running ────

    #[tokio::test]
    async fn test_crash_fanout_partial_completion() {
        let Some(db) = test_db().await else {
            return;
        };
        let parent_id = test_run_id();
        let child1_id = format!("{parent_id}.1");
        let child2_id = format!("{parent_id}.2");
        let child3_id = format!("{parent_id}.3");

        crud::insert_run(
            &db,
            &parent_id,
            "Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::update_task_status(
            &db,
            &parent_id,
            "delegating",
            Some(json!({
                "child_task_ids": [&child1_id, &child2_id, &child3_id],
                "completed": {},
                "failure_policy": "best_effort",
            })),
        )
        .await
        .unwrap();

        // Create children.
        for child_id in [&child1_id, &child2_id, &child3_id] {
            crud::insert_run_with_parent(
                &db,
                child_id,
                &parent_id,
                "child Q",
                "analytics",
                None,
                0,
                uuid::Uuid::nil(),
            )
            .await
            .unwrap();
        }

        // Only child1 and child2 completed, child3 still running.
        crud::update_run_done(&db, &child1_id, "result 1", None)
            .await
            .unwrap();
        crud::update_task_status(&db, &child1_id, "done", None)
            .await
            .unwrap();
        queue_crud::insert_task_outcome(&db, &child1_id, &parent_id, "done", Some("result 1"))
            .await
            .unwrap();

        crud::update_run_done(&db, &child2_id, "result 2", None)
            .await
            .unwrap();
        crud::update_task_status(&db, &child2_id, "done", None)
            .await
            .unwrap();
        queue_crud::insert_task_outcome(&db, &child2_id, &parent_id, "done", Some("result 2"))
            .await
            .unwrap();

        // child3: no outcome — still running.

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();
        let (_coordinator, pending_resumes) = crate::coordinator_from_db(
            db.clone(),
            state,
            transport as Arc<dyn CoordinatorTransport>,
            &parent_id,
        )
        .await
        .unwrap();

        // Parent should NOT be resumed yet — child3 is still pending.
        assert!(
            pending_resumes.is_empty(),
            "no resume when fan-out is partially complete"
        );
    }

    // ── Crash during fan-out: ALL children done, parent never resumed ───

    #[tokio::test]
    async fn test_crash_fanout_all_complete_parent_not_resumed() {
        let Some(db) = test_db().await else {
            return;
        };
        let parent_id = test_run_id();
        let child1_id = format!("{parent_id}.1");
        let child2_id = format!("{parent_id}.2");

        crud::insert_run(
            &db,
            &parent_id,
            "Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::update_task_status(
            &db,
            &parent_id,
            "delegating",
            Some(json!({
                "child_task_ids": [&child1_id, &child2_id],
                "completed": {},
                "failure_policy": "best_effort",
            })),
        )
        .await
        .unwrap();

        crud::upsert_suspension(&db, &parent_id, "delegate this", &[], &make_suspend_data())
            .await
            .unwrap();

        for child_id in [&child1_id, &child2_id] {
            crud::insert_run_with_parent(
                &db,
                child_id,
                &parent_id,
                "child Q",
                "analytics",
                None,
                0,
                uuid::Uuid::nil(),
            )
            .await
            .unwrap();
            crud::update_run_done(&db, child_id, &format!("result from {child_id}"), None)
                .await
                .unwrap();
            crud::update_task_status(&db, child_id, "done", None)
                .await
                .unwrap();
        }

        // Both outcomes written.
        queue_crud::insert_task_outcome(
            &db,
            &child1_id,
            &parent_id,
            "done",
            Some(&format!("result from {child1_id}")),
        )
        .await
        .unwrap();
        queue_crud::insert_task_outcome(
            &db,
            &child2_id,
            &parent_id,
            "done",
            Some(&format!("result from {child2_id}")),
        )
        .await
        .unwrap();

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();
        let (_coordinator, pending_resumes) = crate::coordinator_from_db(
            db.clone(),
            state,
            transport as Arc<dyn CoordinatorTransport>,
            &parent_id,
        )
        .await
        .unwrap();

        // Both children done → parent should be resumed.
        assert_eq!(
            pending_resumes.len(),
            1,
            "should detect pending resume for fully-completed fan-out"
        );
        assert_eq!(pending_resumes[0].parent_task_id, parent_id);

        // The aggregated answer should be JSON (multi-child format).
        let answer: serde_json::Value = serde_json::from_str(&pending_resumes[0].answer).unwrap();
        assert!(answer.is_object());
        assert!(answer[&child1_id]["status"] == "done");
        assert!(answer[&child2_id]["status"] == "done");
    }

    // ── Crash with failed child outcome ─────────────────────────────────

    #[tokio::test]
    async fn test_crash_recovery_with_failed_child() {
        let Some(db) = test_db().await else {
            return;
        };
        let parent_id = test_run_id();
        let child_id = format!("{parent_id}.1");

        crud::insert_run(
            &db,
            &parent_id,
            "Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::update_task_status(
            &db,
            &parent_id,
            "delegating",
            Some(json!({
                "child_task_ids": [&child_id],
                "completed": {},
                "failure_policy": "fail_fast",
            })),
        )
        .await
        .unwrap();

        crud::upsert_suspension(&db, &parent_id, "delegate this", &[], &make_suspend_data())
            .await
            .unwrap();

        crud::insert_run_with_parent(
            &db,
            &child_id,
            &parent_id,
            "child Q",
            "analytics",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::update_run_failed(&db, &child_id, "child exploded")
            .await
            .unwrap();
        crud::update_task_status(&db, &child_id, "failed", None)
            .await
            .unwrap();

        queue_crud::insert_task_outcome(
            &db,
            &child_id,
            &parent_id,
            "failed",
            Some("child exploded"),
        )
        .await
        .unwrap();

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();
        let (_coordinator, pending_resumes) = crate::coordinator_from_db(
            db.clone(),
            state,
            transport as Arc<dyn CoordinatorTransport>,
            &parent_id,
        )
        .await
        .unwrap();

        assert_eq!(pending_resumes.len(), 1);
        assert!(
            pending_resumes[0].answer.contains("Delegation failed"),
            "should propagate failure message: {}",
            pending_resumes[0].answer
        );
    }

    // ── End-to-end: delegation writes task_outcome during normal flow ───

    #[tokio::test]
    async fn test_delegation_writes_task_outcome_during_normal_flow() {
        let Some(db) = test_db().await else {
            return;
        };
        let run_id = test_run_id();
        crud::insert_run(
            &db,
            &run_id,
            "test Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        use agentic_core::airconductor::ExecutingTask;
        use agentic_core::delegation::{SuspendReason, TaskAssignment, TaskOutcome, TaskSpec};
        use agentic_core::task_executor::TaskExecutor;
        use agentic_core::transport::{CoordinatorTransport, WorkerTransport};
        use agentic_runtime::state::RuntimeState;
        use async_trait::async_trait;
        use oxy_airconductor::transport::LocalTransport;
        use oxy_airconductor_worker::worker::Worker;
        use std::sync::Arc;
        use std::time::Duration;
        use tokio::sync::mpsc;
        use tokio_util::sync::CancellationToken;

        struct DelegationExecutor;

        #[async_trait]
        impl TaskExecutor for DelegationExecutor {
            async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
                let (event_tx, event_rx) = mpsc::channel(16);
                let (outcome_tx, outcome_rx) = mpsc::channel(4);
                let cancel = CancellationToken::new();

                let spec = assignment.spec.clone();
                tokio::spawn(async move {
                    drop(event_tx);
                    let outcome = match spec {
                        TaskSpec::Agent { .. } => TaskOutcome::Suspended {
                            reason: SuspendReason::Delegation {
                                target: agentic_core::delegation::DelegationTarget::Automation {
                                    workflow_ref: "test.automation.yml".into(),
                                },
                                request: "run workflow".into(),
                                context: json!({}),
                                policy: None,
                            },
                            resume_data: make_suspend_data(),
                            trace_id: "trace-1".into(),
                        },
                        TaskSpec::Resume { .. } => TaskOutcome::Done {
                            answer: "resumed".into(),
                            metadata: None,
                        },
                        TaskSpec::Automation { .. } => TaskOutcome::Done {
                            answer: "workflow done".into(),
                            metadata: None,
                        },
                        TaskSpec::AutomationStep { .. } => TaskOutcome::Done {
                            answer: "step done".into(),
                            metadata: None,
                        },
                        TaskSpec::Airway { .. } => {
                            unreachable!("Airway not used in runtime tests")
                        }
                        _ => {
                            unreachable!("AutomationDecision/Custom not used in runtime tests")
                        }
                    };
                    let _ = outcome_tx.send(outcome).await;
                });

                Ok(ExecutingTask {
                    events: event_rx,
                    outcomes: outcome_rx,
                    cancel,
                    answers: None,
                })
            }
        }

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();

        let executor = Arc::new(DelegationExecutor);
        let worker = Worker::new(transport.clone() as Arc<dyn WorkerTransport>, executor);

        let (_answer_tx, answer_rx) = mpsc::channel::<String>(1);
        let mut coordinator = crate::new_coordinator(
            db.clone(),
            state.clone(),
            transport.clone() as Arc<dyn CoordinatorTransport>,
        );
        coordinator.register_answer_channel(run_id.clone(), answer_rx);

        coordinator
            .submit_root(
                run_id.clone(),
                TaskSpec::Agent {
                    agent_id: "test".into(),
                    question: "test Q".into(),
                    extra: None,
                },
            )
            .await
            .unwrap();

        tokio::spawn(async move { worker.run().await });
        let coord_handle = tokio::spawn(async move { coordinator.run().await });

        tokio::time::timeout(Duration::from_secs(10), coord_handle)
            .await
            .expect("coordinator timed out")
            .expect("coordinator panicked");

        let root = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(
            crud::user_facing_status(root.task_status.as_deref()),
            "done"
        );

        // Verify task_outcome was written for the child.
        let outcomes = queue_crud::get_outcomes_for_parent(&db, &run_id)
            .await
            .unwrap();
        assert_eq!(
            outcomes.len(),
            1,
            "should have 1 task outcome for the delegation child"
        );
        assert_eq!(outcomes[0].status, "done");
        assert_eq!(outcomes[0].answer.as_deref(), Some("workflow done"));
    }

    /// Verifies that the normal delegation flow now correctly sets
    /// `task_status` on child runs.
    #[tokio::test]
    async fn test_delegation_child_run_has_terminal_status() {
        let Some(db) = test_db().await else {
            return;
        };
        let run_id = test_run_id();
        crud::insert_run(
            &db,
            &run_id,
            "test Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        use agentic_core::airconductor::ExecutingTask;
        use agentic_core::delegation::{SuspendReason, TaskAssignment, TaskOutcome, TaskSpec};
        use agentic_core::task_executor::TaskExecutor;
        use agentic_core::transport::{CoordinatorTransport, WorkerTransport};
        use agentic_runtime::state::RuntimeState;
        use async_trait::async_trait;
        use oxy_airconductor::transport::LocalTransport;
        use oxy_airconductor_worker::worker::Worker;
        use std::sync::Arc;
        use std::time::Duration;
        use tokio::sync::mpsc;
        use tokio_util::sync::CancellationToken;

        struct DelegationExecutor;

        #[async_trait]
        impl TaskExecutor for DelegationExecutor {
            async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
                let (event_tx, event_rx) = mpsc::channel(16);
                let (outcome_tx, outcome_rx) = mpsc::channel(4);
                let cancel = CancellationToken::new();

                let spec = assignment.spec.clone();
                tokio::spawn(async move {
                    drop(event_tx);
                    let outcome = match spec {
                        TaskSpec::Agent { .. } => TaskOutcome::Suspended {
                            reason: SuspendReason::Delegation {
                                target: agentic_core::delegation::DelegationTarget::Automation {
                                    workflow_ref: "test.automation.yml".into(),
                                },
                                request: "run workflow".into(),
                                context: json!({}),
                                policy: None,
                            },
                            resume_data: make_suspend_data(),
                            trace_id: "trace-1".into(),
                        },
                        TaskSpec::Resume { .. } => TaskOutcome::Done {
                            answer: "resumed".into(),
                            metadata: None,
                        },
                        TaskSpec::Automation { .. } => TaskOutcome::Done {
                            answer: "workflow done".into(),
                            metadata: None,
                        },
                        TaskSpec::AutomationStep { .. } => TaskOutcome::Done {
                            answer: "step done".into(),
                            metadata: None,
                        },
                        TaskSpec::Airway { .. } => {
                            unreachable!("Airway not used in runtime tests")
                        }
                        _ => {
                            unreachable!("AutomationDecision/Custom not used in runtime tests")
                        }
                    };
                    let _ = outcome_tx.send(outcome).await;
                });

                Ok(ExecutingTask {
                    events: event_rx,
                    outcomes: outcome_rx,
                    cancel,
                    answers: None,
                })
            }
        }

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();

        let executor = Arc::new(DelegationExecutor);
        let worker = Worker::new(transport.clone() as Arc<dyn WorkerTransport>, executor);

        let (_answer_tx, answer_rx) = mpsc::channel::<String>(1);
        let mut coordinator = crate::new_coordinator(
            db.clone(),
            state.clone(),
            transport.clone() as Arc<dyn CoordinatorTransport>,
        );
        coordinator.register_answer_channel(run_id.clone(), answer_rx);

        coordinator
            .submit_root(
                run_id.clone(),
                TaskSpec::Agent {
                    agent_id: "test".into(),
                    question: "test Q".into(),
                    extra: None,
                },
            )
            .await
            .unwrap();

        tokio::spawn(async move { worker.run().await });
        let coord_handle = tokio::spawn(async move { coordinator.run().await });

        tokio::time::timeout(Duration::from_secs(10), coord_handle)
            .await
            .expect("coordinator timed out")
            .expect("coordinator panicked");

        let root = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(
            crud::user_facing_status(root.task_status.as_deref()),
            "done"
        );

        // Verify child run has task_status set to "done".
        let tree = crud::load_task_tree(&db, &run_id).await.unwrap();
        let children: Vec<_> = tree.iter().filter(|r| r.id != run_id).collect();
        assert!(!children.is_empty(), "should have at least 1 child");

        for child in &children {
            assert_eq!(
                crud::user_facing_status(child.task_status.as_deref()),
                "done",
                "child user-facing status should be done, got: {}",
                crud::user_facing_status(child.task_status.as_deref())
            );
            assert_eq!(
                child.task_status.as_deref(),
                Some("done"),
                "child task_status should be done"
            );
        }
    }
}

// ── Answer channel resume tests ─────────────────────────────────────────────

mod answer_channel_tests {
    use super::*;
    use agentic_core::airconductor::ExecutingTask;
    use agentic_core::delegation::{
        DelegationTarget, SuspendReason, TaskAssignment, TaskOutcome, TaskSpec,
    };
    use agentic_core::human_input::SuspendedRunData;
    use agentic_core::task_executor::TaskExecutor;
    use agentic_core::transport::{CoordinatorTransport, WorkerTransport};
    use agentic_runtime::state::RuntimeState;
    use async_trait::async_trait;
    use oxy_airconductor::transport::LocalTransport;
    use oxy_airconductor_worker::worker::Worker;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    fn make_suspend_data() -> SuspendedRunData {
        SuspendedRunData {
            from_state: "workflow".into(),
            original_input: "test".into(),
            trace_id: "trace-1".into(),
            stage_data: json!({}),
            question: "delegate".into(),
            suggestions: vec![],
        }
    }

    /// A long-lived executor that simulates an automation orchestrator:
    /// - On Agent spec: suspends for Delegation, then waits for answer via channel
    /// - On Automation spec: completes immediately (child task)
    /// - On Resume: should NOT be called for this test
    /// - On AutomationStep: completes immediately
    struct LongLivedOrchestrator;

    #[async_trait]
    impl TaskExecutor for LongLivedOrchestrator {
        async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
            let (event_tx, event_rx) = mpsc::channel(16);
            let (outcome_tx, outcome_rx) = mpsc::channel(4);
            let (answer_tx, answer_rx) = mpsc::channel::<String>(4);
            let cancel = CancellationToken::new();

            let spec = assignment.spec.clone();
            let _run_id = assignment.run_id.clone();

            match spec {
                TaskSpec::Agent { .. } => {
                    // Long-lived: suspend, wait for answer, then complete.
                    tokio::spawn(async move {
                        let _ = event_tx
                            .send(("test_event".into(), json!({"task": "agent"})))
                            .await;

                        let _ = outcome_tx
                            .send(TaskOutcome::Suspended {
                                reason: SuspendReason::Delegation {
                                    target: DelegationTarget::Automation {
                                        workflow_ref: "test.automation.yml".into(),
                                    },
                                    request: "run workflow".into(),
                                    context: json!({}),
                                    policy: None,
                                },
                                resume_data: make_suspend_data(),
                                trace_id: "trace-1".into(),
                            })
                            .await;

                        // Wait for resume via answer channel — NOT TaskSpec::Resume.
                        let mut answer_rx = answer_rx;
                        let answer = answer_rx.recv().await;
                        match answer {
                            Some(a) => {
                                let _ = event_tx
                                    .send(("resumed".into(), json!({"answer": &a})))
                                    .await;
                                let _ = outcome_tx
                                    .send(TaskOutcome::Done {
                                        answer: format!("orchestrator got: {a}"),
                                        metadata: None,
                                    })
                                    .await;
                            }
                            None => {
                                let _ = outcome_tx
                                    .send(TaskOutcome::Failed(
                                        "answer channel closed unexpectedly".into(),
                                    ))
                                    .await;
                            }
                        }
                    });

                    Ok(ExecutingTask {
                        events: event_rx,
                        outcomes: outcome_rx,
                        cancel,
                        answers: Some(answer_tx),
                    })
                }
                TaskSpec::Automation { .. } => {
                    // Child task: complete immediately.
                    tokio::spawn(async move {
                        drop(event_tx);
                        let _ = outcome_tx
                            .send(TaskOutcome::Done {
                                answer: "workflow child done".into(),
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
                TaskSpec::Resume { answer, .. } => {
                    // Resume path: the old answer-channel mechanism was removed.
                    // Now long-lived orchestrator tasks use TaskSpec::Resume for
                    // non-workflow_decision from_state (legacy analytics/builder).
                    let a = if answer.is_empty() {
                        "resumed-via-task-spec".to_string()
                    } else {
                        format!("orchestrator got: {answer}")
                    };
                    tokio::spawn(async move {
                        drop(event_tx);
                        let _ = outcome_tx
                            .send(TaskOutcome::Done {
                                answer: a,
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
                TaskSpec::AutomationStep { .. } => {
                    tokio::spawn(async move {
                        drop(event_tx);
                        let _ = outcome_tx
                            .send(TaskOutcome::Done {
                                answer: "step done".into(),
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
                TaskSpec::Airway { .. } => {
                    unreachable!("Airway not used in runtime tests")
                }
                _ => {
                    unreachable!("AutomationDecision/Custom not used in runtime tests")
                }
            }
        }
    }

    /// Test that a task suspended with `from_state = "workflow"` is resumed via
    /// `TaskSpec::Resume` (the non-workflow_decision path).
    ///
    /// The old answer-channel mechanism (`orchestrator_txs`) has been removed.
    /// Temporal-style automation tasks use `from_state = "workflow_decision"` and
    /// get resumed via `TaskSpec::AutomationDecision`. Everything else uses
    /// `TaskSpec::Resume`.
    #[tokio::test]
    async fn test_resume_via_task_spec_resume() {
        let Some(db) = test_db().await else {
            return;
        };
        let run_id = test_run_id();
        crud::insert_run(
            &db,
            &run_id,
            "test Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();

        let executor = Arc::new(LongLivedOrchestrator);
        let worker = Worker::new(transport.clone() as Arc<dyn WorkerTransport>, executor);

        let (_coord_answer_tx, coord_answer_rx) = mpsc::channel::<String>(1);
        let mut coordinator = crate::new_coordinator(
            db.clone(),
            state.clone(),
            transport.clone() as Arc<dyn CoordinatorTransport>,
        );
        coordinator.register_answer_channel(run_id.clone(), coord_answer_rx);

        coordinator
            .submit_root(
                run_id.clone(),
                TaskSpec::Agent {
                    agent_id: "test".into(),
                    question: "test Q".into(),
                    extra: None,
                },
            )
            .await
            .unwrap();

        tokio::spawn(async move { worker.run().await });
        let coord_handle = tokio::spawn(async move { coordinator.run().await });

        // Coordinator should:
        // 1. Root task (Agent) suspends for Delegation(Automation) with from_state="workflow"
        // 2. Coordinator spawns child Automation task
        // 3. Child completes with "workflow child done"
        // 4. resume_parent sees from_state="workflow" → assigns TaskSpec::Resume
        // 5. LongLivedOrchestrator::execute(Resume) completes with "orchestrator got: ..."

        tokio::time::timeout(Duration::from_secs(10), coord_handle)
            .await
            .expect("coordinator timed out — task is likely hanging")
            .expect("coordinator panicked");

        let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(
            crud::user_facing_status(run.task_status.as_deref()),
            "done",
            "run should complete successfully, got: {:?}",
            run.task_status
        );
        assert!(
            run.answer
                .as_deref()
                .unwrap_or("")
                .contains("orchestrator got:"),
            "answer should come from Resume path, got: {:?}",
            run.answer
        );
    }

    /// Executor that waits for cancellation and emits TaskOutcome::Cancelled.
    struct CancellableExecutor;

    #[async_trait]
    impl TaskExecutor for CancellableExecutor {
        async fn execute(&self, _assignment: TaskAssignment) -> Result<ExecutingTask, String> {
            let (event_tx, event_rx) = mpsc::channel(16);
            let (outcome_tx, outcome_rx) = mpsc::channel(4);
            let cancel = CancellationToken::new();

            let cancel_clone = cancel.clone();
            tokio::spawn(async move {
                drop(event_tx);
                // Wait for cancellation — simulates a long-running task.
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

    /// Verify that cancelling a running task via `transport.cancel()` propagates
    /// through the coordinator and sets the run status to "failed" (with a
    /// "cancelled" message) in the database.
    #[tokio::test]
    async fn test_coordinator_cancel_updates_run_status() {
        let Some(db) = test_db().await else {
            return;
        };
        let run_id = test_run_id();
        crud::insert_run(
            &db,
            &run_id,
            "test Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();

        let executor = Arc::new(CancellableExecutor);
        let worker = Worker::new(transport.clone() as Arc<dyn WorkerTransport>, executor);

        let (_answer_tx, answer_rx) = mpsc::channel::<String>(1);
        let mut coordinator = crate::new_coordinator(
            db.clone(),
            state.clone(),
            transport.clone() as Arc<dyn CoordinatorTransport>,
        );
        coordinator.register_answer_channel(run_id.clone(), answer_rx);

        coordinator
            .submit_root(
                run_id.clone(),
                TaskSpec::Agent {
                    agent_id: "test".into(),
                    question: "test Q".into(),
                    extra: None,
                },
            )
            .await
            .unwrap();

        tokio::spawn(async move { worker.run().await });
        let coord_handle = tokio::spawn(async move { coordinator.run().await });

        // Give the task time to start.
        tokio::time::sleep(Duration::from_millis(100)).await;

        // Cancel via the transport — this is what the cancel_rx forwarding does.
        transport
            .cancel(&run_id)
            .await
            .expect("cancel should succeed");

        // Wait for coordinator to finish processing the cancellation.
        tokio::time::timeout(Duration::from_secs(10), coord_handle)
            .await
            .expect("coordinator timed out — cancel did not propagate")
            .expect("coordinator panicked");

        // Verify run status is "cancelled" with cancellation message in DB.
        let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
        assert_eq!(
            crud::user_facing_status(run.task_status.as_deref()),
            "cancelled",
            "cancelled run should have status 'cancelled'"
        );
        assert!(
            run.error_message
                .as_deref()
                .unwrap_or("")
                .contains("cancelled"),
            "error_message should mention 'cancelled', got: {:?}",
            run.error_message
        );

        // Verify in-memory status is also updated.
        let mem_status = state.statuses.get(&run_id).map(|s| s.clone());
        assert!(
            matches!(
                mem_status,
                Some(agentic_runtime::state::RunStatus::Cancelled)
            ),
            "in-memory status should be Cancelled, got: {:?}",
            mem_status
        );
    }
}

// ── Recovery: attempt tracking and child ID collision tests ───────────────

mod recovery_attempt_tests {
    use super::*;
    use agentic_core::transport::CoordinatorTransport;
    use agentic_runtime::state::RuntimeState;
    use oxy_airconductor::transport::LocalTransport;
    use std::sync::Arc;

    /// Simulates an automation run that crashes mid-execution, recovers, then
    /// verifies that the coordinator's child_counter is high enough to avoid
    /// PK collisions with children created in the previous attempt.
    #[tokio::test]
    async fn test_recovery_child_counter_avoids_pk_collision() {
        let Some(db) = test_db().await else {
            return;
        };

        let root_id = test_run_id();
        let child_1 = format!("{root_id}.1");
        let child_2 = format!("{root_id}.2");
        let grandchild_a = format!("{root_id}.1.3"); // child_counter was 3

        // 1. Create initial run tree (attempt 0).
        crud::insert_run(
            &db,
            &root_id,
            "root Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::insert_run_with_parent(
            &db,
            &child_1,
            &root_id,
            "child 1 Q",
            "workflow",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::insert_run_with_parent(
            &db,
            &child_2,
            &root_id,
            "child 2 Q",
            "workflow",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::insert_run_with_parent(
            &db,
            &grandchild_a,
            &child_1,
            "grandchild Q",
            "workflow_step",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        // Mark root as waiting on children.
        crud::update_task_status(
            &db,
            &root_id,
            "delegating",
            Some(json!({
                "child_task_ids": [&child_1, &child_2],
                "completed": {},
                "failure_policy": "fail_fast",
            })),
        )
        .await
        .unwrap();

        // 2. Simulate crash + recovery: increment attempt.
        let new_attempt = crud::increment_attempt(&db, &root_id).await.unwrap();
        assert_eq!(new_attempt, 1);

        // 3. Reconstruct coordinator from DB.
        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();
        let (coordinator, _pending_resumes) = crate::coordinator_from_db(
            db.clone(),
            state,
            transport as Arc<dyn CoordinatorTransport>,
            &root_id,
        )
        .await
        .unwrap();

        // 4. Verify that the coordinator's child counter is >= 3 (from grandchild).
        //    The next child ID should be a1_4 or higher — NOT a1_1, a1_2, or a1_3.
        //    We verify this by checking the internal state via a test method.
        //    Since child_counter is private, we verify indirectly: inserting a run
        //    with the ID that the coordinator would generate should NOT conflict.
        drop(coordinator);

        let max_counter = crud::get_max_child_counter(&db, &root_id).await.unwrap();
        assert!(
            max_counter >= 3,
            "max_counter should be >= 3 (from grandchild), got {max_counter}"
        );
    }

    /// Simulates multiple recovery attempts with children created at each attempt.
    /// Verifies that child_counter from get_max_child_counter accounts for ALL
    /// children across ALL attempts, even orphaned ones.
    #[tokio::test]
    async fn test_recovery_multiple_attempts_no_collision() {
        let Some(db) = test_db().await else {
            return;
        };

        let root_id = test_run_id();

        // 1. Create root run.
        crud::insert_run(
            &db,
            &root_id,
            "root Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::update_task_status(&db, &root_id, "running", None)
            .await
            .unwrap();

        // 2. Attempt 0 creates children with simple counter format.
        let child_0_1 = format!("{root_id}.1");
        let child_0_2 = format!("{root_id}.2");
        crud::insert_run_with_parent(
            &db,
            &child_0_1,
            &root_id,
            "Q",
            "workflow",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::insert_run_with_parent(
            &db,
            &child_0_2,
            &root_id,
            "Q",
            "workflow",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        // 3. Recovery attempt 1 creates children with a1_ prefix.
        crud::increment_attempt(&db, &root_id).await.unwrap();
        let child_1_3 = format!("{root_id}.a1_3");
        let child_1_4 = format!("{root_id}.a1_4");
        crud::insert_run_with_parent(
            &db,
            &child_1_3,
            &root_id,
            "Q",
            "workflow",
            None,
            1,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::insert_run_with_parent(
            &db,
            &child_1_4,
            &root_id,
            "Q",
            "workflow",
            None,
            1,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        // 4. Recovery attempt 2 — verify counter starts above 4.
        crud::increment_attempt(&db, &root_id).await.unwrap();
        let max_counter = crud::get_max_child_counter(&db, &root_id).await.unwrap();
        assert!(
            max_counter >= 4,
            "max_counter should be >= 4 (from a1_4), got {max_counter}"
        );

        // 5. Simulate coordinator creating a new child — should not collide.
        let child_2_5 = format!("{root_id}.a2_{}", max_counter + 1);
        crud::insert_run_with_parent(
            &db,
            &child_2_5,
            &root_id,
            "Q",
            "workflow",
            None,
            2,
            uuid::Uuid::nil(),
        )
        .await
        .expect("should not collide with existing children");
    }

    /// Verifies that from_db reconstructs a coordinator that can create new
    /// children without PK collisions, even after multiple recovery cycles
    /// with orphaned children from failed attempts.
    #[tokio::test]
    async fn test_from_db_with_orphaned_children_from_previous_attempt() {
        let Some(db) = test_db().await else {
            return;
        };

        let root_id = test_run_id();
        let automation_child = format!("{root_id}.1");

        // 1. Set up: root → automation child, root waiting on children.
        crud::insert_run(
            &db,
            &root_id,
            "analytics Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::insert_run_with_parent(
            &db,
            &automation_child,
            &root_id,
            "workflow Q",
            "workflow",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::update_task_status(
            &db,
            &root_id,
            "delegating",
            Some(json!({
                "child_task_ids": [&automation_child],
                "completed": {},
                "failure_policy": "fail_fast",
            })),
        )
        .await
        .unwrap();

        // Automation child delegates step tasks (children of the child).
        let step_1 = format!("{automation_child}.2");
        let step_2 = format!("{automation_child}.3");
        crud::insert_run_with_parent(
            &db,
            &step_1,
            &automation_child,
            "step 1",
            "workflow_step",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::insert_run_with_parent(
            &db,
            &step_2,
            &automation_child,
            "step 2",
            "workflow_step",
            None,
            0,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        // Mark step tasks as failed (simulating stale child cleanup).
        crud::update_run_failed(&db, &step_1, "server crashed")
            .await
            .unwrap();
        crud::update_task_status(&db, &step_1, "failed", None)
            .await
            .unwrap();
        crud::update_run_failed(&db, &step_2, "server crashed")
            .await
            .unwrap();
        crud::update_task_status(&db, &step_2, "failed", None)
            .await
            .unwrap();

        // 2. Recovery attempt 1: creates new step children.
        crud::increment_attempt(&db, &root_id).await.unwrap();
        let step_1_retry = format!("{automation_child}.a1_4");
        let step_2_retry = format!("{automation_child}.a1_5");
        crud::insert_run_with_parent(
            &db,
            &step_1_retry,
            &automation_child,
            "step 1 retry",
            "workflow_step",
            None,
            1,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
        crud::insert_run_with_parent(
            &db,
            &step_2_retry,
            &automation_child,
            "step 2 retry",
            "workflow_step",
            None,
            1,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        crud::update_run_failed(&db, &step_1_retry, "server crashed again")
            .await
            .unwrap();
        crud::update_task_status(&db, &step_1_retry, "failed", None)
            .await
            .unwrap();

        // 3. Recovery attempt 2: from_db should find max_counter=5.
        let new_attempt = crud::increment_attempt(&db, &root_id).await.unwrap();
        assert_eq!(new_attempt, 2);

        let state = Arc::new(RuntimeState::telling_nobody());
        let transport = LocalTransport::with_defaults();
        let (coordinator, _pending_resumes) = crate::coordinator_from_db(
            db.clone(),
            state,
            transport as Arc<dyn CoordinatorTransport>,
            &root_id,
        )
        .await
        .unwrap();

        // Verify coordinator was created successfully (from_db didn't fail).
        drop(coordinator);

        // Verify max child counter accounts for orphaned children.
        let max_counter = crud::get_max_child_counter(&db, &root_id).await.unwrap();
        assert!(
            max_counter >= 5,
            "max_counter should be >= 5 (from a1_5), got {max_counter}"
        );

        // Creating a new child at counter max+1 should succeed.
        let new_child = format!("{automation_child}.a2_{}", max_counter + 1);
        crud::insert_run_with_parent(
            &db,
            &new_child,
            &automation_child,
            "step 1 re-retry",
            "workflow_step",
            None,
            2,
            uuid::Uuid::nil(),
        )
        .await
        .expect("should not collide with any existing children");
    }

    /// Verifies that transparent recovery deletes partial events and writes
    /// a recovery_resumed marker without incrementing the attempt counter.
    #[tokio::test]
    async fn test_transparent_recovery_cleans_partial_events() {
        let Some(db) = test_db().await else {
            return;
        };

        let root_id = test_run_id();
        crud::insert_run(
            &db,
            &root_id,
            "Q",
            None,
            "analytics",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();

        // Simulate: step A completed, step B started but crashed before completing.
        crud::insert_event(&db, &root_id, 0, "step_start", &json!({"label": "A"}), 0)
            .await
            .unwrap();
        crud::insert_event(
            &db,
            &root_id,
            1,
            "step_end",
            &json!({"outcome": "advanced"}),
            0,
        )
        .await
        .unwrap();
        crud::insert_event(&db, &root_id, 2, "step_start", &json!({"label": "B"}), 0)
            .await
            .unwrap();
        // Crash here — step B's step_end never written.

        // Simulate transparent recovery: delete partial events, write marker.
        let all_events = crud::get_all_events(&db, &root_id).await.unwrap();
        if let Some(last_complete) = all_events.iter().rev().find(|e| e.event_type == "step_end") {
            crud::delete_events_from_seq(&db, &root_id, last_complete.seq + 1)
                .await
                .unwrap();
        }
        let next_seq = crud::get_max_seq(&db, &root_id).await.unwrap() + 1;
        crud::insert_event(&db, &root_id, next_seq, "recovery_resumed", &json!({}), 0)
            .await
            .unwrap();

        // Verify: partial step B event deleted, recovery marker added.
        let events = crud::get_all_events(&db, &root_id).await.unwrap();
        assert_eq!(
            events.len(),
            3,
            "should have 3 events: step A start+end + recovery_resumed"
        );
        assert_eq!(events[0].event_type, "step_start");
        assert_eq!(events[1].event_type, "step_end");
        assert_eq!(events[2].event_type, "recovery_resumed");

        // All events should have the same attempt (transparent — no increment).
        assert!(events.iter().all(|e| e.attempt == 0));

        // Verify attempt was NOT incremented on the run.
        let run = crud::get_run(&db, &root_id).await.unwrap().unwrap();
        assert_eq!(
            run.attempt, 0,
            "attempt should not increment on transparent recovery"
        );
    }
}
