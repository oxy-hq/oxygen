//! The queue ports write what the direct calls write (domain AC1c).
//!
//! `DurableTaskQueue` adapts the kernel `TaskQueue` and `TaskStore` ports to
//! the queue's crud, so switching a call site to a port must change no row.
//! Each test drives the same step twice, once directly on one run and once
//! through the port on another, and compares what each left; the enqueue test
//! also runs the port inside a transaction, which is what callers that queue
//! with their own writes do.
//!
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(task_queue_port_test)'

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskSpec;
use agentic_core::task_queue::{
    ChildOutcome, NewTask, OutcomeStatus, OwnedTerminal, QueueStatus, TaskQueue, TaskStore,
};
use agentic_runtime::crud;
use oxy_airconductor::crud as queue_crud;
use oxy_airconductor::task_queue::DurableTaskQueue;
use sea_orm::{ConnectionTrait, DatabaseConnection, TransactionTrait};

use crate::queue_support::test_db;

fn spec() -> TaskSpec {
    TaskSpec::Agent {
        agent_id: "test-agent".into(),
        question: "q".into(),
        extra: None,
    }
}

async fn run(db: &DatabaseConnection) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    crud::insert_run(db, &id, "q", None, "analytics", None, uuid::Uuid::nil())
        .await
        .expect("insert run");
    id
}

/// The columns an enqueue writes, without the ids and clocks.
async fn queued(db: &DatabaseConnection, task_id: &str) -> (String, serde_json::Value, bool) {
    let row = queue_crud::get_queue_entry(db, task_id)
        .await
        .unwrap()
        .expect("queue row");
    (row.queue_status, row.spec, row.scope_owned)
}

fn new_task<'a>(id: &'a str, spec: &'a TaskSpec, scope: TaskScope) -> NewTask<'a> {
    NewTask {
        task_id: id,
        run_id: id,
        parent_task_id: None,
        spec,
        policy: None,
        scope,
        available_at: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_enqueue_writes_the_same_row_either_way_and_reads_back_through_the_port() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let spec = spec();
    for scope in [TaskScope::Scoped, TaskScope::Global] {
        let direct = run(&db).await;
        let port = run(&db).await;
        let in_tx = run(&db).await;
        queue_crud::enqueue_task(&db, &direct, &direct, None, &spec, None, scope)
            .await
            .unwrap();
        DurableTaskQueue
            .enqueue(&db, new_task(&port, &spec, scope))
            .await
            .unwrap();
        let tx = db.begin().await.unwrap();
        TaskQueue::enqueue(&DurableTaskQueue, &tx, new_task(&in_tx, &spec, scope))
            .await
            .unwrap();
        assert!(
            queue_crud::get_queue_entry(&db, &in_tx)
                .await
                .unwrap()
                .is_none(),
            "nothing is visible before the transaction commits"
        );
        tx.commit().await.unwrap();

        assert_eq!(queued(&db, &port).await, queued(&db, &direct).await);
        assert_eq!(queued(&db, &in_tx).await, queued(&db, &direct).await);
        let entry = DurableTaskQueue
            .entry(&db, &port)
            .await
            .unwrap()
            .expect("entry");
        assert_eq!(entry.status, QueueStatus::Queued);
        assert_eq!(entry.scope, scope, "scope_owned reads back as the scope");
        assert_eq!(entry.run_id, port);
        assert!(entry.worker_id.is_none());
        assert_eq!(
            entry.claim_count, 0,
            "claim_count reads back: never claimed"
        );
    }
    assert!(
        TaskQueue::<DatabaseConnection>::entry(&DurableTaskQueue, &db, "no-such-task")
            .await
            .unwrap()
            .is_none()
    );
}

/// The columns an enqueue writes that a policy or a delay can change, without
/// the ids and clocks: the [`queued`] columns, the policy, how many claims it
/// gets, its deferral streak, and the delay — `None` when the row is
/// claimable from its creation, the instant otherwise.
async fn queued_with_policy(
    db: &DatabaseConnection,
    task_id: &str,
) -> (
    (String, serde_json::Value, bool),
    Option<serde_json::Value>,
    i32,
    i32,
    bool,
    Option<sea_orm::prelude::DateTimeWithTimeZone>,
) {
    let row = queue_crud::get_queue_entry(db, task_id)
        .await
        .unwrap()
        .expect("queue row");
    let delay = (row.available_at != row.created_at).then_some(row.available_at);
    (
        (row.queue_status, row.spec, row.scope_owned),
        row.policy,
        row.max_claims,
        row.retry_attempt,
        row.first_deferred_at.is_some(),
        delay,
    )
}

fn retry_policy() -> agentic_core::delegation::TaskPolicy {
    agentic_core::delegation::TaskPolicy {
        retry: Some(agentic_core::delegation::RetryPolicy {
            max_retries: 2,
            backoff: agentic_core::delegation::BackoffStrategy::Fixed { delay_ms: 500 },
            retry_on: vec![],
        }),
        fallback_targets: vec![],
    }
}

/// A custom-app function's task, queued through the port
/// (`app_function_queue`, domain AC1e 0c-2 D), leaves the row the direct
/// enqueue left for the same task, both claimable now and delayed (an event's
/// `delaySeconds`), on the caller's transaction.
#[tokio::test(flavor = "multi_thread")]
async fn an_app_function_task_queues_the_same_row_now_and_delayed() {
    use agentic_runtime::app_function_queue::{
        AppFunctionSeed, enqueue_app_function_task, enqueue_app_function_task_at,
    };
    use agentic_runtime::app_function_task::{APP_FUNCTION_KIND, AppFunctionTask};
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let mut task = AppFunctionTask::new(uuid::Uuid::new_v4().to_string(), "on-order");
    task.trigger = Some("event".into());
    task.input = Some(serde_json::json!({ "id": 7 }));
    let spec = TaskSpec::Custom {
        kind: APP_FUNCTION_KIND.into(),
        payload: task.to_payload(),
    };
    let policy = retry_policy();
    let at = (chrono::Utc::now() + chrono::Duration::seconds(90)).fixed_offset();

    for delayed in [None, Some(at)] {
        let direct = run(&db).await;
        let scope = TaskScope::Global;
        match delayed {
            None => {
                queue_crud::enqueue_task(&db, &direct, &direct, None, &spec, Some(&policy), scope)
                    .await
                    .unwrap()
            }
            Some(at) => queue_crud::queue::enqueue_task_at(
                &db,
                &direct,
                &direct,
                None,
                &spec,
                Some(&policy),
                scope,
                at,
            )
            .await
            .unwrap(),
        }

        let seed = AppFunctionSeed {
            workspace_id: uuid::Uuid::new_v4(),
            policy: Some(policy.clone()),
            task: task.clone(),
            concurrency: None,
        };
        let tx = db.begin().await.unwrap();
        let port = match delayed {
            None => enqueue_app_function_task(&tx, &DurableTaskQueue, seed).await,
            Some(at) => enqueue_app_function_task_at(&tx, &DurableTaskQueue, seed, at).await,
        }
        .expect("queue through the port");
        assert!(
            queue_crud::get_queue_entry(&db, &port)
                .await
                .unwrap()
                .is_none(),
            "nothing is visible before the transaction commits"
        );
        tx.commit().await.unwrap();

        let (port_row, direct_row) = (
            queued_with_policy(&db, &port).await,
            queued_with_policy(&db, &direct).await,
        );
        assert_eq!(port_row, direct_row, "delayed: {delayed:?}");
        assert_eq!(port_row.5.is_some(), delayed.is_some(), "the delay is kept");
    }
}

/// A keyed app-function task queues once while one is live: a second enqueue
/// of the same app, environment, function and key joins the first and leaves
/// no run row behind; another key, function or environment queues its own;
/// and once the first task is finished the same key queues new work.
#[tokio::test(flavor = "multi_thread")]
async fn a_keyed_app_function_task_queues_once_while_live() {
    use agentic_runtime::app_function_queue::{
        AppFunctionSeed, SeededOnce, enqueue_app_function_task_once,
    };
    use agentic_runtime::app_function_task::AppFunctionTask;
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let app = uuid::Uuid::new_v4().to_string();
    let seed = |function: &str, environment: Option<&str>| {
        let mut task = AppFunctionTask::new(app.clone(), function);
        task.trigger = Some("task".into());
        task.environment = environment.map(str::to_string);
        AppFunctionSeed {
            workspace_id: uuid::Uuid::new_v4(),
            policy: None,
            task,
            concurrency: None,
        }
    };
    let once = |seed, key: &'static str| {
        let db = db.clone();
        async move {
            enqueue_app_function_task_once(&db, &DurableTaskQueue, seed, None, key)
                .await
                .expect("keyed enqueue")
        }
    };

    let SeededOnce::Queued(first) = once(seed("run-pipeline", None), "wake:1").await else {
        panic!("the first enqueue queues");
    };
    assert_eq!(
        once(seed("run-pipeline", None), "wake:1").await,
        SeededOnce::Joined(first.clone()),
        "a live task holding the key is joined"
    );
    for (function, environment, key, what) in [
        ("run-pipeline", None, "wake:2", "another key"),
        ("other-fn", None, "wake:1", "another function"),
        (
            "run-pipeline",
            Some("dev-a1"),
            "wake:1",
            "another environment",
        ),
    ] {
        let other = once(seed(function, environment), key).await;
        assert!(
            matches!(other, SeededOnce::Queued(_)),
            "{what} queues its own"
        );
    }

    // A joined enqueue rolled its run row back: only the queued ones exist.
    let runs = db
        .query_one_raw(sea_orm::Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT count(*)::bigint AS n FROM agentic_runs WHERE question = $1",
            [format!("fn:{app}/run-pipeline").into()],
        ))
        .await
        .unwrap()
        .expect("a count")
        .try_get::<i64>("", "n")
        .unwrap();
    assert_eq!(runs, 3, "the joined call left no run behind");

    // Once the first task is finished, its key is free again.
    queue_crud::queue::set_queue_status_unowned(&db, &first, "completed")
        .await
        .unwrap();
    assert!(
        matches!(
            once(seed("run-pipeline", None), "wake:1").await,
            SeededOnce::Queued(id) if id != first
        ),
        "a finished task frees its key"
    );
}

/// The live cap counts one app environment's keyed tasks: past it an enqueue
/// is refused and leaves nothing behind, a key already held still joins, the
/// app's other environment and another app are not counted, and a finished
/// task frees its place.
#[tokio::test(flavor = "multi_thread")]
async fn the_live_cap_counts_one_app_environment() {
    use agentic_runtime::app_function_queue::{
        AppFunctionSeed, KeyedEnqueue, SeededOnce, enqueue_app_function_task_capped,
    };
    use agentic_runtime::app_function_task::AppFunctionTask;
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let app = uuid::Uuid::new_v4().to_string();
    let seed = |app: &str, environment: Option<&str>| {
        let mut task = AppFunctionTask::new(app.to_string(), "step");
        task.trigger = Some("task".into());
        task.environment = environment.map(str::to_string);
        AppFunctionSeed {
            workspace_id: uuid::Uuid::new_v4(),
            policy: None,
            task,
            concurrency: None,
        }
    };
    let capped = |seed, key: &'static str| {
        let db = db.clone();
        async move {
            let keyed = KeyedEnqueue {
                available_at: None,
                key,
                live_cap: Some(2),
            };
            enqueue_app_function_task_capped(&db, &DurableTaskQueue, seed, keyed)
                .await
                .expect("capped enqueue")
        }
    };

    let SeededOnce::Queued(first) = capped(seed(&app, None), "k1").await else {
        panic!("under the cap");
    };
    assert!(matches!(
        capped(seed(&app, None), "k2").await,
        SeededOnce::Queued(_)
    ));
    assert_eq!(capped(seed(&app, None), "k3").await, SeededOnce::Full(3));
    assert_eq!(
        capped(seed(&app, None), "k1").await,
        SeededOnce::Joined(first.clone()),
        "a held key joins at the cap"
    );
    assert!(
        matches!(
            capped(seed(&app, Some("dev-a1")), "k3").await,
            SeededOnce::Queued(_)
        ),
        "another environment has its own count"
    );
    let other_app = uuid::Uuid::new_v4().to_string();
    assert!(matches!(
        capped(seed(&other_app, None), "k3").await,
        SeededOnce::Queued(_)
    ));
    let refused = db
        .query_one_raw(sea_orm::Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT count(*)::bigint AS n FROM agentic_runs WHERE question = $1",
            [format!("fn:{app}/step").into()],
        ))
        .await
        .unwrap()
        .expect("a count")
        .try_get::<i64>("", "n")
        .unwrap();
    assert_eq!(
        refused, 3,
        "k1, k2 and the sandbox's k3; the refused one left nothing"
    );

    queue_crud::queue::set_queue_status_unowned(&db, &first, "completed")
        .await
        .unwrap();
    assert!(
        matches!(capped(seed(&app, None), "k3").await, SeededOnce::Queued(_)),
        "a finished task frees its place"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_and_an_unowned_terminal_write_answer_the_same_either_way() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let spec = spec();
    let direct = run(&db).await;
    let port = run(&db).await;
    for id in [&direct, &port] {
        queue_crud::enqueue_task(&db, id, id, None, &spec, None, TaskScope::Global)
            .await
            .unwrap();
    }

    let direct_write =
        queue_crud::set_terminal_status_owned(&db, &direct, "not-the-owner", None, "completed")
            .await
            .unwrap();
    let port_write = DurableTaskQueue
        .set_terminal_status_owned(
            &db,
            OwnedTerminal {
                task_id: &port,
                worker_id: "not-the-owner",
                claim_epoch: None,
                status: QueueStatus::Completed,
            },
        )
        .await
        .unwrap();
    assert_eq!(port_write, direct_write);

    let direct_cancelled = queue_crud::cancel_queued_tasks_for_run(&db, &direct)
        .await
        .unwrap();
    let port_cancelled = DurableTaskQueue.cancel_for_run(&db, &port).await.unwrap();
    assert_eq!(port_cancelled, direct_cancelled);
    assert_eq!(queued(&db, &port).await, queued(&db, &direct).await);
    assert_eq!(
        DurableTaskQueue
            .entry(&db, &port)
            .await
            .unwrap()
            .unwrap()
            .status,
        QueueStatus::Cancelled
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_outcome_records_the_same_row_either_way_and_reads_back() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let direct = run(&db).await;
    let port = run(&db).await;
    let (direct_child, port_child) = (format!("{direct}.1"), format!("{port}.1"));
    for (parent, child) in [(&direct, &direct_child), (&port, &port_child)] {
        crud::insert_child_run(&db, child, parent, "c", "analytics", 0, None)
            .await
            .unwrap();
    }

    queue_crud::insert_task_outcome(&db, &direct_child, &direct, "timed_out", Some("late"))
        .await
        .unwrap();
    let outcome = ChildOutcome {
        child_task_id: &port_child,
        parent_task_id: &port,
        status: OutcomeStatus::TimedOut,
        answer: Some("late"),
    };
    // Twice: an upsert, so recorded once.
    DurableTaskQueue.record_outcome(&db, outcome).await.unwrap();
    DurableTaskQueue.record_outcome(&db, outcome).await.unwrap();

    let direct_rows = queue_crud::get_outcomes_for_parent(&db, &direct)
        .await
        .unwrap();
    let port_rows = queue_crud::get_outcomes_for_parent(&db, &port)
        .await
        .unwrap();
    let shape = |rows: &[oxy_airconductor::entity::task_outcome::Model]| {
        rows.iter()
            .map(|r| (r.status.clone(), r.answer.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(shape(&port_rows), shape(&direct_rows));
    let read = DurableTaskQueue
        .outcomes_for_parent(&db, &port)
        .await
        .unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].status, OutcomeStatus::TimedOut);
    assert_eq!(read[0].child_id, port_child);
    assert_eq!(read[0].answer.as_deref(), Some("late"));
}

/// What a child's end left: its run row and its outcome row.
async fn child_end(
    db: &DatabaseConnection,
    parent: &str,
    child: &str,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Vec<(String, Option<String>)>,
) {
    let run = crud::get_run(db, child).await.unwrap().expect("child run");
    let outcomes = queue_crud::get_outcomes_for_parent(db, parent)
        .await
        .unwrap()
        .into_iter()
        .map(|o| (o.status, o.answer))
        .collect();
    (run.task_status, run.answer, run.error_message, outcomes)
}

async fn parent_and_child(db: &DatabaseConnection) -> (String, String) {
    let parent = run(db).await;
    let child = format!("{parent}.1");
    crud::insert_child_run(db, &child, &parent, "c", "analytics", 0, None)
        .await
        .unwrap();
    (parent, child)
}

/// `complete_child_*_txn` writes the child's run row and its outcome row
/// through the two ports on one transaction; the same two writes made
/// directly on one transaction leave the same rows.
#[tokio::test(flavor = "multi_thread")]
async fn a_child_ends_with_the_same_rows_through_the_ports() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    for (status, answer, error) in [
        ("done", Some("42"), None),
        ("failed", None, Some("boom")),
        ("timed_out", None, Some("late")),
    ] {
        let (direct_parent, direct_child) = parent_and_child(&db).await;
        let (port_parent, port_child) = parent_and_child(&db).await;

        let tx = db.begin().await.unwrap();
        crud::complete_child_run(&tx, &direct_child, status, answer, error)
            .await
            .unwrap();
        queue_crud::insert_task_outcome(
            &tx,
            &direct_child,
            &direct_parent,
            status,
            answer.or(error),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();

        match answer {
            Some(answer) => crate::child_end_txn::complete_child_done_txn(
                &db,
                &port_child,
                &port_child,
                &port_parent,
                answer,
            )
            .await
            .unwrap(),
            None => crate::child_end_txn::complete_child_failed_txn(
                &db,
                &port_child,
                &port_child,
                &port_parent,
                crate::child_end_txn::ChildFailure {
                    status,
                    error_message: error.unwrap(),
                },
            )
            .await
            .unwrap(),
        }

        assert_eq!(
            child_end(&db, &port_parent, &port_child).await,
            child_end(&db, &direct_parent, &direct_child).await,
            "{status}"
        );
    }
}

/// A status no outcome names is refused before anything is written.
#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_child_status_writes_nothing() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (parent, child) = parent_and_child(&db).await;
    assert!(
        crate::child_end_txn::complete_child_failed_txn(
            &db,
            &child,
            &child,
            &parent,
            crate::child_end_txn::ChildFailure {
                status: "exploded",
                error_message: "x",
            },
        )
        .await
        .is_err()
    );
    let run = crud::get_run(&db, &child).await.unwrap().unwrap();
    assert_eq!(run.task_status.as_deref(), Some("running"));
    assert!(
        queue_crud::get_outcomes_for_parent(&db, &parent)
            .await
            .unwrap()
            .is_empty()
    );
}

/// `retire_run` cancels the tree's queue rows and fails its run rows through
/// the two ports on one transaction; the same two writes made directly leave
/// the same rows.
#[tokio::test(flavor = "multi_thread")]
async fn a_retire_leaves_the_same_rows_through_the_ports() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let spec = spec();
    let (direct, direct_child) = parent_and_child(&db).await;
    let (port, port_child) = parent_and_child(&db).await;
    for root in [&direct, &port] {
        queue_crud::enqueue_task(&db, root, root, None, &spec, None, TaskScope::Global)
            .await
            .unwrap();
    }

    let tx = db.begin().await.unwrap();
    queue_crud::cancel_queued_tasks_for_run(&tx, &direct)
        .await
        .unwrap();
    crud::fail_tree(&tx, &direct, "recovery failed: gone")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    crud::retire_run(&db, &port, "gone", &crate::retire_ports())
        .await
        .unwrap();

    for (p, d) in [(&port, &direct), (&port_child, &direct_child)] {
        let (pr, dr) = (
            crud::get_run(&db, p).await.unwrap().unwrap(),
            crud::get_run(&db, d).await.unwrap().unwrap(),
        );
        assert_eq!(
            (pr.task_status, pr.error_message),
            (dr.task_status, dr.error_message)
        );
    }
    assert_eq!(queued(&db, &port).await, queued(&db, &direct).await);
    assert_eq!(
        DurableTaskQueue
            .entry(&db, &port)
            .await
            .unwrap()
            .unwrap()
            .status,
        QueueStatus::Cancelled
    );
}
