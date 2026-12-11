//! The shared-database fixtures the runtime's tests seed queue rows with.
//!
//! They were `eviction_safety_test`'s and `router_test`'s, which moved to
//! `oxy-airconductor`'s integration group with the queue (AC1); the tests
//! that stay here still need them.

use std::time::Duration;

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
