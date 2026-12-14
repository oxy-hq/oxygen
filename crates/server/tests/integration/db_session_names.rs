//! The Postgres session names, against a real server: what a session is called
//! is decided in its startup packet, so the only honest check is to open
//! sessions and ask them.
//!
//! Each test owns an empty database (`common::empty_db`) and its own process
//! (nextest), which is what lets it name the process and point the process
//! pool somewhere without reaching another test.

use oxy_platform::db::{
    DirectEndpoint, MIGRATION_APPLICATION_NAME, MigrationSessionSettings, close_migration_pool,
    configure_application_name, establish_connection, listener_factory_from_env,
    open_migration_pool,
};
use sea_orm::DatabaseConnection;

use crate::common;

fn point_process_at(url: &str) {
    // SAFETY: single-threaded test setup, in a process of this test's own.
    unsafe {
        std::env::set_var("OXY_DATABASE_URL", url);
        std::env::remove_var("OXY_DATABASE_AUTH_MODE");
        std::env::remove_var("OXY_DATABASE_DIRECT_URL");
        std::env::remove_var("OXY_DATABASE_DIRECT_HOST");
    }
}

async fn application_name(db: &DatabaseConnection) -> String {
    sqlx::query_scalar("SELECT current_setting('application_name')")
        .fetch_one(db.get_postgres_connection_pool())
        .await
        .expect("read application_name")
}

/// The process pool carries the name on every physical connection, a migration
/// pool opened beside it is `oxy-migrate` whatever the process is called, and a
/// LISTEN connection adds `-listen`.
#[tokio::test]
async fn each_kind_of_session_carries_its_name() {
    let (_owner, url) = common::empty_db().await;
    point_process_at(&url);
    assert!(configure_application_name("oxy-serve"));

    let db = establish_connection().await.expect("the process pool");
    assert_eq!(application_name(&db).await, "oxy-serve");

    // Every physical connection, not only the first: hold several open at
    // once so the pool has to connect again, and ask each.
    let pool = db.get_postgres_connection_pool();
    let mut held = Vec::new();
    for _ in 0..3 {
        let mut conn = pool.acquire().await.expect("another connection");
        let name: String = sqlx::query_scalar("SELECT current_setting('application_name')")
            .fetch_one(&mut *conn)
            .await
            .expect("read application_name");
        assert_eq!(name, "oxy-serve");
        held.push(conn);
    }
    drop(held);

    let migration = open_migration_pool(
        &db,
        MigrationSessionSettings::default(),
        &DirectEndpoint::default(),
    )
    .await
    .expect("a migration pool");
    assert_eq!(
        application_name(&migration).await,
        MIGRATION_APPLICATION_NAME
    );
    close_migration_pool(&migration).await;
    // Opening the migration pool renamed nothing that serves requests.
    assert_eq!(application_name(&db).await, "oxy-serve");

    let factory = listener_factory_from_env().expect("a listener factory");
    let config = factory().await.expect("listener connect config");
    assert_eq!(config.get_application_name(), Some("oxy-serve-listen"));
}

/// A process nobody named sends no name, as before names existed: the server's
/// default (empty) applies.
#[tokio::test]
async fn an_unnamed_process_sends_no_name() {
    let (_owner, url) = common::empty_db().await;
    point_process_at(&url);

    let db = establish_connection().await.expect("the process pool");
    assert_eq!(application_name(&db).await, "");

    let factory = listener_factory_from_env().expect("a listener factory");
    let config = factory().await.expect("listener connect config");
    assert_eq!(config.get_application_name(), None);
}
