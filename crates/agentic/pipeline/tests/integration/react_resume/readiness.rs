//! A served react start on a real Postgres warehouse whose login role the
//! read-only backstop refuses: the run fails with the reason before any model
//! call.

use agentic_connector::{DatabaseConnector, PostgresConnector};
use agentic_runtime::migration::RuntimeMigrator;

use super::*;

/// The shared test server's own login is its superuser, which can write
/// server files, so the read-only backstop refuses it. The person gets one
/// `error` row that names the database, and neither engine starts.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_on_a_superuser_warehouse_fails_with_the_reason() {
    let db = db().await;
    let url = oxy_test_utils::containers::shared_db_url::<RuntimeMigrator>().await;
    let warehouse = PostgresConnector::from_dsn(&url, false).expect("the test server's DSN");
    let host = Arc::new(Host {
        connector: Some(Arc::new(warehouse) as Arc<dyn DatabaseConnector>),
        ..Host::build(true, vec![])
    });
    let ws = Uuid::new_v4();
    let run_id = queued_chat(&db, ws).await;
    latency_pass(&db, ws, &host).await;
    let run = until(&db, &run_id, "the refused run never ended", ended).await;

    assert_eq!(run.task_status.as_deref(), Some("failed"));
    let rows = rows(&db, &run_id).await;
    let errors: Vec<_> = rows.iter().filter(|(t, _)| t == "error").collect();
    assert_eq!(errors.len(), 1, "{rows:?}");
    let message = errors[0].1["message"].as_str().unwrap();
    assert!(
        message.starts_with("Oxygen couldn't confirm that") && message.contains("least-privilege"),
        "{message}"
    );
    assert_eq!(host.engines_built.load(Ordering::SeqCst), 0);
    assert_eq!(host.fsm_params.load(Ordering::SeqCst), 0, "not the fsm");
    assert_eq!(count(&rows, "react_turn"), 0, "{rows:?}");
}
