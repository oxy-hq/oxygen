//! Against a real Postgres, skipped without `OXY_DATABASE_URL`. Each test uses
//! keys of its own, so they never contend with each other or a running app.

use std::time::Duration;

use sea_orm::{DatabaseConnection, SqlxPostgresConnector};
use serial_test::serial;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use uuid::Uuid;

use super::*;

/// A pool whose sessions end any transaction left idle for 100 ms: a lock
/// held in a transaction would not survive it.
fn app() -> Option<DatabaseConnection> {
    let url = std::env::var("OXY_DATABASE_URL").ok()?;
    // The lock sessions take the pool's endpoint, as a process that set no
    // direct endpoint does.
    unsafe { std::env::remove_var("OXY_DATABASE_AUTH_MODE") };
    let options: PgConnectOptions = url.parse().expect("OXY_DATABASE_URL parses");
    let options = options.options([("idle_in_transaction_session_timeout", "100ms")]);
    let pool = PgPoolOptions::new()
        .max_connections(8)
        .connect_lazy_with(options);
    Some(SqlxPostgresConnector::from_sqlx_postgres_pool(pool))
}

fn fresh_key() -> i64 {
    Uuid::new_v4().as_u64_pair().0 as i64
}

/// Whether a transaction on `app`'s pool can take `key`'s transaction lock:
/// the scope every unconverted taker uses.
async fn xact_lock_free(app: &DatabaseConnection, sql: &str, key: AdvisoryKey) -> bool {
    let mut txn = app.get_postgres_connection_pool().begin().await.unwrap();
    let query = sqlx::query_scalar::<_, bool>(sqlx::AssertSqlSafe(sql.to_string()));
    let got = match key {
        AdvisoryKey::Id(k) => query.bind(k).fetch_one(&mut *txn).await,
        AdvisoryKey::Text(k) => query.bind(k).fetch_one(&mut *txn).await,
    }
    .unwrap();
    txn.rollback().await.unwrap();
    got
}

/// The point of the module: the holding session has no transaction open, so
/// an idle-in-transaction limit has nothing to end. It shows as `idle`, holds
/// the advisory lock, and the pool's 100 ms limit is in force on it.
#[tokio::test]
#[serial]
async fn the_lock_is_held_with_no_transaction_open() {
    let Some(app) = app() else { return };
    let key = fresh_key();
    let mut lock = SessionLock::try_acquire(&app, AdvisoryKey::Id(key))
        .await
        .unwrap()
        .expect("a free key is taken");
    let pid = lock.backend_pid().await;

    let pool = app.get_postgres_connection_pool();
    let (state, in_txn): (String, bool) =
        sqlx::query_as("SELECT state, xact_start IS NOT NULL FROM pg_stat_activity WHERE pid = $1")
            .bind(pid)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(state, "idle");
    assert!(!in_txn, "no transaction is open on the lock's session");
    let held: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_locks WHERE pid = $1 AND locktype = 'advisory' AND granted",
    )
    .bind(pid)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(held, 1);
    lock.release().await;
}

/// A session lock and a transaction lock on one key exclude each other, in
/// both directions, so converting one taker keeps it exclusive with the rest.
#[tokio::test]
#[serial]
async fn it_excludes_takers_of_either_scope() {
    let Some(app) = app() else { return };
    let key = fresh_key();
    let xact = "SELECT pg_try_advisory_xact_lock($1)";

    let lock = SessionLock::try_acquire(&app, AdvisoryKey::Id(key))
        .await
        .unwrap()
        .expect("a free key is taken");
    assert!(
        SessionLock::try_acquire(&app, AdvisoryKey::Id(key))
            .await
            .unwrap()
            .is_none(),
        "a second session lock is refused"
    );
    assert!(!xact_lock_free(&app, xact, AdvisoryKey::Id(key)).await);
    lock.release().await;
    assert!(xact_lock_free(&app, xact, AdvisoryKey::Id(key)).await);

    // And the other way: a transaction holding the key refuses the session lock.
    let mut txn = app.get_postgres_connection_pool().begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(key)
        .execute(&mut *txn)
        .await
        .unwrap();
    assert!(
        SessionLock::try_acquire(&app, AdvisoryKey::Id(key))
            .await
            .unwrap()
            .is_none()
    );
    txn.rollback().await.unwrap();
}

/// A text key is the key `pg_advisory_xact_lock(hashtextextended($1, 0))`
/// takes, so the overlay copy's converted lock still excludes the old form.
#[tokio::test]
#[serial]
async fn a_text_key_is_postgres_hash_of_it() {
    let Some(app) = app() else { return };
    let key = format!("session-lock-test:{}", Uuid::new_v4());
    let xact = "SELECT pg_try_advisory_xact_lock(hashtextextended($1, 0))";
    let lock = SessionLock::try_acquire(&app, AdvisoryKey::Text(key.clone()))
        .await
        .unwrap()
        .expect("a free key is taken");
    assert!(!xact_lock_free(&app, xact, AdvisoryKey::Text(key.clone())).await);
    lock.release().await;
    assert!(xact_lock_free(&app, xact, AdvisoryKey::Text(key)).await);
}

/// A holder dropped without `release` (a cancelled task, a timeout around
/// its work) closes its session, and the server frees the key: its connection
/// never goes back to the pool still holding it. The close is spawned, so wait
/// for the key, up to a bound. Asked from another pool: a session lock is
/// reentrant, so the holding session itself would always get it again.
#[tokio::test]
#[serial]
async fn a_dropped_holder_frees_the_key() {
    let (Some(app), Some(other)) = (app(), app()) else {
        return;
    };
    let key = fresh_key();
    let lock = SessionLock::try_acquire(&app, AdvisoryKey::Id(key))
        .await
        .unwrap()
        .expect("a free key is taken");
    drop(lock);
    let again = SessionLock::acquire(&other, AdvisoryKey::Id(key), Duration::from_secs(10))
        .await
        .unwrap();
    assert!(
        again.is_some(),
        "the dropped holder's session released the key"
    );
    again.unwrap().release().await;
}

/// `acquire` waits for a holder to let go, and gives up when `wait` passes.
#[tokio::test]
#[serial]
async fn acquire_waits_for_the_holder_and_no_longer() {
    let Some(app) = app() else { return };
    let key = fresh_key();
    let lock = SessionLock::try_acquire(&app, AdvisoryKey::Id(key))
        .await
        .unwrap()
        .expect("a free key is taken");
    assert!(
        SessionLock::acquire(&app, AdvisoryKey::Id(key), Duration::ZERO)
            .await
            .unwrap()
            .is_none(),
        "held, and no time to wait"
    );
    let waiter = {
        let app = app.clone();
        tokio::spawn(async move {
            SessionLock::acquire(&app, AdvisoryKey::Id(key), Duration::from_secs(30)).await
        })
    };
    lock.release().await;
    let got = waiter.await.unwrap().unwrap();
    assert!(got.is_some(), "the waiter took the key once it was let go");
    got.unwrap().release().await;
}
