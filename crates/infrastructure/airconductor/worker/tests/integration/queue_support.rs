//! The shared-database fixtures the runtime's tests seed queue rows with.
//!
//! A copy of agentic-runtime's `tests/integration/queue_support.rs`, taken
//! when the worker cases that use it moved here with the worker (AC1 PR 2).
//! `seed_task` lives only here: its one user moved.

use std::time::Duration;

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskSpec;
use agentic_runtime::crud;
use agentic_runtime::migration::RuntimeMigrator;
use sea_orm::{Database, DatabaseConnection};

/// Spin up (or reuse) the shared Postgres testcontainer and return `(url, db)`,
/// migrated central-then-runtime (production order — see
/// `oxy_test_utils::migration`).
pub(crate) async fn test_db_with_url() -> Option<(String, DatabaseConnection)> {
    let url = oxy_test_utils::containers::shared_db_url::<RuntimeMigrator>().await;

    let mut db = None;
    for attempt in 0..10 {
        match Database::connect(&url).await {
            Ok(conn) => {
                db = Some(conn);
                break;
            }
            Err(e) if attempt < 9 => {
                tokio::time::sleep(Duration::from_millis(500)).await;
                eprintln!("test_db: attempt {attempt} failed: {e}");
            }
            Err(e) => panic!("failed to connect after 10 retries: {e}"),
        }
    }
    let db = db.unwrap();
    oxy_test_utils::migration::migrate_shared_test_db::<RuntimeMigrator>(&url, &db)
        .await
        .expect("shared migrations failed")
        .finish()
        .await;
    Some((url, db))
}

/// [`test_db_with_url`] without the url.
pub(crate) async fn test_db() -> Option<DatabaseConnection> {
    test_db_with_url().await.map(|(_, db)| db)
}

/// Seed a run plus one queued task, and return `(run_id, task_id)`.
pub(crate) async fn seed_task(
    db: &DatabaseConnection,
    source_type: &str,
    scope: TaskScope,
) -> (String, String) {
    let run_id = format!("ev-{}", uuid::Uuid::new_v4());
    crud::insert_run(db, &run_id, "Q", None, source_type, None, uuid::Uuid::nil())
        .await
        .unwrap();
    oxy_airconductor::crud::enqueue_task(
        db,
        &run_id,
        &run_id,
        None,
        &TaskSpec::Agent {
            agent_id: "test-agent".to_string(),
            question: "q".to_string(),
            extra: None,
        },
        None,
        scope,
    )
    .await
    .unwrap();
    (run_id.clone(), run_id)
}
