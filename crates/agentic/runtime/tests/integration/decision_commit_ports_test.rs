//! An automation decision's writes through the ports leave what its raw SQL
//! left (domain AC1d).
//!
//! `agentic-automation`'s decision commit used to write the run record and
//! the decision task's queue row itself, in raw SQL on its own transaction. It
//! now writes them through `RunLedgerTx::{append_events, set_terminal}` and
//! `TaskStore::set_status_unowned`. Each test makes the same writes twice in
//! the commit's order (events, queue row, run row), once with the statements
//! the commit ran before (the oracle, copied here verbatim) on one run and
//! once through the ports on another, and compares the rows each left and the
//! run-event notifications each sent.
//!
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(decision_commit_ports_test)'

use std::collections::HashSet;
use std::time::Duration;

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskSpec;
use agentic_core::run_ledger::{LedgerEvents, LedgerTerminal, RunLedgerTx};
use agentic_core::task_queue::{QueueStatus, TaskStore};
use agentic_runtime::crud;
use agentic_runtime::run_ledger::DurableRunLedger;
use futures::StreamExt;
use oxy_airconductor::crud as queue_crud;
use oxy_airconductor::task_queue::DurableTaskQueue;
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DatabaseTransaction, DbErr,
    FromQueryResult, Statement, TransactionTrait,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::queue_support::test_db_with_url as test_db;

// ── The oracle: the decision commit's statements before AC1d ────────────────

async fn old_append_events(
    txn: &DatabaseTransaction,
    run_id: &str,
    events: &[(String, Value)],
    attempt: i32,
) -> Result<(), DbErr> {
    #[derive(FromQueryResult)]
    struct MaxSeqRow {
        max_seq: Option<i64>,
    }
    if events.is_empty() {
        return Ok(());
    }
    let row = MaxSeqRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT MAX(seq) AS max_seq FROM agentic_run_events WHERE run_id = $1",
        [run_id.into()],
    ))
    .one(txn)
    .await?;
    let next_seq = row.and_then(|r| r.max_seq).map(|s| s + 1).unwrap_or(0);
    crud::append_events(txn, run_id, next_seq, events, attempt).await
}

async fn old_set_queue_status(
    txn: &DatabaseTransaction,
    task_id: &str,
    status: &str,
) -> Result<(), DbErr> {
    txn.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_task_queue SET queue_status = $1, updated_at = $2 WHERE task_id = $3",
        [
            status.into(),
            chrono::Utc::now().fixed_offset().into(),
            task_id.into(),
        ],
    ))
    .await?;
    Ok(())
}

async fn old_set_run_terminal(
    txn: &DatabaseTransaction,
    run_id: &str,
    status: &str,
    answer: Option<&str>,
    error: Option<&str>,
) -> Result<(), DbErr> {
    txn.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_runs SET task_status = $1, answer = COALESCE($2, answer), \
         error_message = COALESCE($3, error_message), updated_at = $4 WHERE id = $5",
        [
            status.into(),
            answer.into(),
            error.into(),
            chrono::Utc::now().fixed_offset().into(),
            run_id.into(),
        ],
    ))
    .await?;
    crud::notify_run_events(txn, run_id).await
}

// ── Fixtures ────────────────────────────────────────────────────────────────

/// A queued run with one event already in its log, so an append continues
/// the sequence rather than starting it.
async fn queued_run(db: &DatabaseConnection) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    crud::insert_run(db, &id, "q", None, "workflow", None, uuid::Uuid::nil())
        .await
        .unwrap();
    let spec = TaskSpec::Agent {
        agent_id: "a".into(),
        question: "q".into(),
        extra: None,
    };
    queue_crud::enqueue_task(db, &id, &id, None, &spec, None, TaskScope::Global)
        .await
        .unwrap();
    crud::insert_event(db, &id, 0, "step_started", &json!({ "n": 0 }), 0)
        .await
        .unwrap();
    id
}

/// What the writes left: the run row's outcome columns, the event log in
/// order, and the queue row's status.
#[derive(Debug, PartialEq)]
struct Left {
    task_status: Option<String>,
    answer: Option<String>,
    error_message: Option<String>,
    events: Vec<(i64, String, Value, i32)>,
    queue_status: String,
}

async fn left(db: &DatabaseConnection, run_id: &str) -> Left {
    let run = crud::get_run(db, run_id).await.unwrap().unwrap();
    let events = crud::get_all_events(db, run_id)
        .await
        .unwrap()
        .into_iter()
        .map(|e| (e.seq, e.event_type, e.payload, e.attempt))
        .collect();
    let queue = queue_crud::get_queue_entry(db, run_id)
        .await
        .unwrap()
        .unwrap();
    Left {
        task_status: run.task_status,
        answer: run.answer,
        error_message: run.error_message,
        events,
        queue_status: queue.queue_status,
    }
}

/// A connection LISTENing on the run-event channel, and the run ids its
/// notifications carry. `LISTEN` has returned before this does, so nothing
/// committed after it can be missed.
pub(super) async fn listen(url: &str) -> mpsc::UnboundedReceiver<String> {
    let (client, mut connection) = tokio_postgres::connect(url, tokio_postgres::NoTls)
        .await
        .expect("listener connects");
    let (tx, rx) = mpsc::unbounded_channel();
    let mut messages = futures::stream::poll_fn(move |cx| connection.poll_message(cx));
    tokio::spawn(async move {
        while let Some(Ok(message)) = messages.next().await {
            if let tokio_postgres::AsyncMessage::Notification(n) = message
                && tx.send(n.payload().to_string()).is_err()
            {
                break;
            }
        }
    });
    client
        .batch_execute(&format!(
            "LISTEN {}",
            agentic_core::airconductor::RUN_EVENTS_CHANNEL
        ))
        .await
        .expect("LISTEN");
    // Keep the client alive with the receiver: dropping it closes the
    // connection the notifications arrive on.
    tokio::spawn(async move {
        let _client = client;
        std::future::pending::<()>().await;
    });
    rx
}

/// Wait until every id in `want` has been notified at least once.
async fn notified(rx: &mut mpsc::UnboundedReceiver<String>, want: &[&str]) -> HashSet<String> {
    let mut seen = HashSet::new();
    let wanted: HashSet<String> = want.iter().map(ToString::to_string).collect();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !wanted.is_subset(&seen) {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(run_id)) => {
                seen.insert(run_id);
            }
            _ => break,
        }
    }
    seen.retain(|id| wanted.contains(id));
    seen
}

// ── Tests ───────────────────────────────────────────────────────────────────

/// A decision that completes the automation: events, the queue row
/// `completed`, the run `done` with its answer. Then one that fails it.
#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_decision_writes_the_same_rows_and_notifies_the_same_run() {
    let Some((url, db)) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let events = vec![
        ("step_completed".to_string(), json!({ "n": 1 })),
        ("automation_done".to_string(), json!({ "answer": "42" })),
    ];
    for (task_status, queue_status, answer, error) in [
        ("done", QueueStatus::Completed, Some("42"), None),
        ("failed", QueueStatus::Failed, None, Some("step 2 failed")),
    ] {
        let (oracle, ported) = (queued_run(&db).await, queued_run(&db).await);
        let mut rx = listen(&url).await;

        let txn = db.begin().await.unwrap();
        old_append_events(&txn, &oracle, &events, 0).await.unwrap();
        old_set_queue_status(&txn, &oracle, queue_status.as_str())
            .await
            .unwrap();
        old_set_run_terminal(&txn, &oracle, task_status, answer, error)
            .await
            .unwrap();
        txn.commit().await.unwrap();

        let txn = db.begin().await.unwrap();
        let ledger = DurableRunLedger;
        let append = LedgerEvents {
            run_id: &ported,
            events: &events,
            attempt: 0,
        };
        ledger.append_events(&txn, append).await.unwrap();
        DurableTaskQueue
            .set_status_unowned(&txn, &ported, queue_status)
            .await
            .unwrap();
        let end = LedgerTerminal {
            run_id: &ported,
            task_status,
            answer,
            error,
        };
        ledger.set_terminal(&txn, end).await.unwrap();
        txn.commit().await.unwrap();

        assert_eq!(
            left(&db, &ported).await,
            left(&db, &oracle).await,
            "{task_status}"
        );
        let seen = notified(&mut rx, &[&oracle, &ported]).await;
        assert!(
            seen.contains(&oracle) && seen.contains(&ported),
            "{task_status}: both commits wake the run's streams; saw {seen:?}"
        );
    }
}

/// A decision with no events still ends the run and still notifies, as the
/// raw statement did.
#[tokio::test(flavor = "multi_thread")]
async fn no_events_writes_nothing_to_the_log_and_still_notifies() {
    let Some((url, db)) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (oracle, ported) = (queued_run(&db).await, queued_run(&db).await);
    let mut rx = listen(&url).await;

    let txn = db.begin().await.unwrap();
    old_append_events(&txn, &oracle, &[], 0).await.unwrap();
    old_set_run_terminal(&txn, &oracle, "done", Some("ok"), None)
        .await
        .unwrap();
    txn.commit().await.unwrap();

    let txn = db.begin().await.unwrap();
    let none = LedgerEvents {
        run_id: &ported,
        events: &[],
        attempt: 0,
    };
    DurableRunLedger.append_events(&txn, none).await.unwrap();
    let end = LedgerTerminal {
        run_id: &ported,
        task_status: "done",
        answer: Some("ok"),
        error: None,
    };
    DurableRunLedger.set_terminal(&txn, end).await.unwrap();
    txn.commit().await.unwrap();

    assert_eq!(left(&db, &ported).await, left(&db, &oracle).await);
    let seen = notified(&mut rx, &[&oracle, &ported]).await;
    assert!(
        seen.contains(&oracle) && seen.contains(&ported),
        "saw {seen:?}"
    );
}
