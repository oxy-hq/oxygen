//! What an ask for a model-written insight queues (`insights_ai::asking`): one
//! run per subject, asked again only once it has ended without a `done` note,
//! and never while it is still on its way, so two people retrying at once pay
//! for one call.

use oxy_server::custom_apps_serve_door::serve::insights_ai::asking::{AskError, queue_ask};
use oxy_server::custom_apps_serve_door::serve::insights_ai::task::{InsightsAiTask, Subject};
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use uuid::Uuid;

use crate::common::{Schema, test_db_with};

fn task() -> InsightsAiTask {
    InsightsAiTask {
        app_id: Uuid::new_v4(),
        app_slug: "ops".into(),
        org_id: Uuid::new_v4(),
        workspace_id: Uuid::new_v4(),
        base_path: "/customer-apps/acme/ops/".into(),
        environment: "production".into(),
        subject: Subject::Session {
            chunks: 4,
            recording_id: Uuid::new_v4().to_string(),
        },
    }
}

async fn ask(db: &DatabaseConnection, task: &InsightsAiTask, latest: Option<&str>) -> bool {
    let latest = latest.map(str::to_string);
    queue_ask(db, task, || async move { Ok(latest) })
        .await
        .expect("ask")
}

async fn queue_status(db: &DatabaseConnection, run_id: &str) -> Option<String> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT queue_status FROM agentic_task_queue WHERE task_id = $1",
            [run_id.into()],
        ))
        .await
        .expect("read the queue");
    row.map(|r| r.try_get::<String>("", "queue_status").expect("status"))
}

async fn set_queue_status(db: &DatabaseConnection, run_id: &str, status: &str) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_task_queue SET queue_status = $2 WHERE task_id = $1",
        [run_id.into(), status.into()],
    ))
    .await
    .expect("set the queue status");
}

#[tokio::test]
async fn a_repeat_ask_queues_nothing_while_the_run_is_on_its_way() {
    let db = test_db_with(Schema::All).await;
    let task = task();
    let run_id = task.run_id();
    assert!(ask(&db, &task, None).await, "the first ask queues the run");
    assert!(!ask(&db, &task, None).await, "a repeat while it is queued");
    set_queue_status(&db, &run_id, "claimed").await;
    assert!(
        !ask(&db, &task, Some("failed")).await,
        "a retry while it runs"
    );
    assert_eq!(queue_status(&db, &run_id).await.as_deref(), Some("claimed"));
}

#[tokio::test]
async fn a_failed_note_is_asked_again_once_however_many_retry() {
    let db = test_db_with(Schema::All).await;
    let task = task();
    let run_id = task.run_id();
    assert!(ask(&db, &task, None).await);
    set_queue_status(&db, &run_id, "failed").await;
    assert!(
        ask(&db, &task, Some("failed")).await,
        "the ended run goes back on the queue"
    );
    assert_eq!(queue_status(&db, &run_id).await.as_deref(), Some("queued"));
    // A second person, or a second tab, retrying the same failed note.
    assert!(!ask(&db, &task, Some("failed")).await);
    // A run that died without writing a note is asked again the same way.
    set_queue_status(&db, &run_id, "dead").await;
    assert!(ask(&db, &task, None).await);
}

#[tokio::test]
async fn a_done_note_is_never_paid_for_twice() {
    let db = test_db_with(Schema::All).await;
    let task = task();
    let run_id = task.run_id();
    assert!(ask(&db, &task, None).await);
    set_queue_status(&db, &run_id, "completed").await;
    assert!(!ask(&db, &task, Some("done")).await);
    assert_eq!(
        queue_status(&db, &run_id).await.as_deref(),
        Some("completed")
    );
}

#[tokio::test]
async fn a_run_whose_ended_task_was_purged_is_queued_again() {
    let db = test_db_with(Schema::All).await;
    let task = task();
    let run_id = task.run_id();
    assert!(ask(&db, &task, None).await);
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "DELETE FROM agentic_task_queue WHERE task_id = $1",
        [run_id.clone().into()],
    ))
    .await
    .expect("purge the task");
    assert!(ask(&db, &task, Some("failed")).await);
    assert_eq!(queue_status(&db, &run_id).await.as_deref(), Some("queued"));
}

#[tokio::test]
async fn notes_that_cannot_be_read_queue_nothing_and_say_so() {
    let db = test_db_with(Schema::All).await;
    let task = task();
    assert!(ask(&db, &task, None).await);
    let refused = queue_ask(&db, &task, || async {
        Err("clickhouse is down".to_string())
    })
    .await;
    assert!(matches!(refused, Err(AskError::Notes(_))), "{refused:?}");
}
