//! The full test database the runtime's modules share: central, runtime and
//! analytics migrations, with the queue tables cleared.
//!
//! These were `integration_tests`'s, which moved to
//! `oxy-airconductor-worker`'s integration group with the worker (AC1 PR 2,
//! with its own copy); the modules that stay here still need them.

use agentic_runtime::migration::RuntimeMigrator;
use sea_orm::{Database, DatabaseConnection};

/// Get a database connection for testing: this run's shared test database
/// (`oxy_test_utils::containers::shared_db_url`), or OXY_DATABASE_URL if set. Shared with sibling
/// modules (e.g. `run_feed_test`) so they don't copy the container setup.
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

/// The URL [`test_db`] connects to, for a test that needs a database of its
/// own in the same server (`root_task_id_migration_test`).
pub(crate) async fn test_db_url() -> Option<String> {
    test_db().await?;
    Some(oxy_test_utils::containers::shared_db_url::<RuntimeMigrator>().await)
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
