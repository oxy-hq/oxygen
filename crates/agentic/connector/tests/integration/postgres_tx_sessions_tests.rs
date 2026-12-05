//! Integration tests for `TxSessionCache`: one-shot transactions that reuse a
//! connection (`postgres_tx::sessions`), the path `ctx.oltp.{query,exec}`
//! takes within one function invocation.
//!
//! Against a real Postgres, as `postgres_tx_tests` is, because what is asserted
//! — which backend ran a statement, what a session still holds after its
//! reset, whether a socket closed — is the server's. A connection is told
//! apart by its backend's pid and start time, so a reused pid never passes for
//! the same connection.
//!
//! Run with:
//!
//!   cargo nextest run -p agentic-connector --features postgres \
//!     --test integration -E 'test(postgres_tx_sessions_tests)'

#![cfg(feature = "postgres")]

use std::sync::Arc;
use std::time::Duration;

use agentic_connector::postgres_tx::{SessionTarget, TxSessionCache};
use agentic_connector::{DatabaseConnector, PostgresConnector, SqlTransaction};
use serde_json::{Value, json};

use super::postgres_tests::{Dsn, test_dsn};

/// The test database as a key/value DSN, with libpq `options` when given.
fn dsn_string(dsn: &Dsn, options: &str) -> String {
    let base = format!(
        "host={} port={} user={} password={} dbname={}",
        dsn.host, dsn.port, dsn.user, dsn.password, dsn.database
    );
    if options.is_empty() {
        base
    } else {
        format!("{base} options={options}")
    }
}

/// A fresh cache and a target on the test database, or skip.
macro_rules! cache_or_skip {
    ($options:expr) => {
        match test_dsn().await {
            Some(dsn) => (
                Arc::new(TxSessionCache::default()),
                SessionTarget::from_dsn(&dsn_string(&dsn, $options), false).expect("target"),
                dsn,
            ),
            None => {
                eprintln!("skipping: Docker not available and OXY_TEST_POSTGRES_URL not set");
                return;
            }
        }
    };
}

/// Which backend `tx` runs on: its pid, and that pid with its start time (in
/// microseconds since the epoch, which no session's time zone changes).
async fn backend(tx: &mut dyn SqlTransaction) -> (i64, String) {
    let rows = tx
        .query(
            "SELECT pg_backend_pid()::int8 AS pid, \
             (extract(epoch FROM backend_start) * 1000000)::int8::text AS started \
             FROM pg_catalog.pg_stat_activity WHERE pid = pg_backend_pid()",
            &[],
        )
        .await
        .expect("read the backend");
    let pid = rows[0]["pid"].as_i64().expect("pid");
    let started = rows[0]["started"].as_str().expect("start time");
    (pid, format!("{pid}@{started}"))
}

/// One statement in its own transaction, as `ctx.oltp.query` runs it: begin,
/// read the backend, commit.
async fn statement_backend(cache: &Arc<TxSessionCache>, target: &SessionTarget) -> (i64, String) {
    let mut tx = cache.begin(target).await.expect("begin");
    let id = backend(&mut *tx).await;
    tx.commit().await.expect("commit");
    id
}

/// The one value `sql` returns, read in a transaction of its own.
async fn scalar(tx: &mut dyn SqlTransaction, sql: &str) -> Value {
    let rows = tx.query(sql, &[]).await.expect(sql);
    rows[0]["v"].clone()
}

/// Whether the backend `id` (from [`backend`]) is still connected, seen from
/// a connection of its own.
async fn connected(dsn: &Dsn, id: &(i64, String)) -> bool {
    let observer =
        PostgresConnector::new(&dsn.host, dsn.port, &dsn.user, &dsn.password, &dsn.database);
    let mut tx = observer.begin_transaction().await.expect("observer");
    let rows = tx
        .query(
            "SELECT count(*)::int8 AS n FROM pg_catalog.pg_stat_activity WHERE pid = $1 \
             AND (extract(epoch FROM backend_start) * 1000000)::int8::text = $2",
            &[
                json!(id.0),
                json!(id.1.split_once('@').expect("pid@start").1),
            ],
        )
        .await
        .expect("observe");
    tx.rollback().await.expect("close observer");
    rows[0]["n"].as_i64() == Some(1)
}

/// Wait for the backend `id` to be gone: the server ends it once our socket
/// closes, which it notices on its own time. A condition, polled, with a
/// bound that only a connection left open would reach.
async fn assert_closed(dsn: &Dsn, id: &(i64, String)) {
    for _ in 0..200 {
        if !connected(dsn, id).await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("backend {} is still connected", id.1);
}

// ── One connection for the invocation's statements ─────────────────────────

#[tokio::test]
async fn sequential_statements_share_one_connection() {
    let (cache, target, _) = cache_or_skip!("");
    let first = statement_backend(&cache, &target).await;
    for _ in 0..4 {
        assert_eq!(statement_backend(&cache, &target).await, first);
    }
    assert_eq!(cache.opened(), 1, "five statements, one connect");
}

/// Each statement is still its own transaction: a new transaction id every
/// time, and nothing open between them.
#[tokio::test]
async fn each_statement_is_its_own_transaction() {
    let (cache, target, _) = cache_or_skip!("");
    let mut ids = Vec::new();
    for _ in 0..3 {
        let mut tx = cache.begin(&target).await.expect("begin");
        let v = scalar(&mut *tx, "SELECT pg_current_xact_id()::text AS v").await;
        let in_block = scalar(&mut *tx, "SELECT current_setting('statement_timeout') AS v").await;
        assert_eq!(in_block, json!("30s"), "the SET LOCAL guards are in force");
        tx.commit().await.expect("commit");
        ids.push(v);
    }
    ids.dedup();
    assert_eq!(ids.len(), 3, "three transactions: {ids:?}");
    assert_eq!(cache.opened(), 1);
}

// ── A failed or abandoned statement ────────────────────────────────────────

#[tokio::test]
async fn a_failed_statement_rolls_back_and_its_connection_is_replaced() {
    let (cache, target, dsn) = cache_or_skip!("");
    let table = "tx_sessions_failed_t";
    let mut tx = cache.begin(&target).await.expect("begin");
    tx.exec(&format!("DROP TABLE IF EXISTS {table}"), &[])
        .await
        .expect("drop");
    tx.exec(&format!("CREATE TABLE {table} (id int4 primary key)"), &[])
        .await
        .expect("create");
    tx.exec(&format!("INSERT INTO {table} (id) VALUES (1)"), &[])
        .await
        .expect("insert 1");
    let kept = backend(&mut *tx).await;
    tx.commit().await.expect("commit");

    // A write, then a statement the server rejects: the caller rolls back,
    // as `oltp_op` does.
    let mut tx = cache.begin(&target).await.expect("begin");
    assert_eq!(backend(&mut *tx).await, kept, "reused");
    tx.exec(&format!("INSERT INTO {table} (id) VALUES (2)"), &[])
        .await
        .expect("insert 2");
    tx.exec(&format!("INSERT INTO {table} (id) VALUES (1)"), &[])
        .await
        .expect_err("duplicate key");
    tx.rollback().await.expect("rollback");
    assert_closed(&dsn, &kept).await;

    let mut tx = cache.begin(&target).await.expect("begin");
    let next = backend(&mut *tx).await;
    assert_ne!(next, kept, "a poisoned connection is never reused");
    let n = scalar(
        &mut *tx,
        &format!("SELECT count(*)::int8 AS v FROM {table}"),
    )
    .await;
    assert_eq!(
        n,
        json!(1),
        "the failed statement's transaction rolled back"
    );
    tx.exec(&format!("DROP TABLE {table}"), &[])
        .await
        .expect("drop");
    tx.commit().await.expect("commit");
    assert_eq!(cache.opened(), 2);
    assert_eq!(
        statement_backend(&cache, &target).await,
        next,
        "reuse resumes"
    );
}

/// A commit of a block a statement aborted is refused, and that connection
/// is closed too.
#[tokio::test]
async fn a_poisoned_commit_closes_its_connection() {
    let (cache, target, dsn) = cache_or_skip!("");
    let mut tx = cache.begin(&target).await.expect("begin");
    let poisoned = backend(&mut *tx).await;
    tx.query("SELECT 1/0 AS v", &[])
        .await
        .expect_err("division by zero");
    tx.commit()
        .await
        .expect_err("an aborted block does not commit");
    assert_closed(&dsn, &poisoned).await;
    assert_ne!(statement_backend(&cache, &target).await, poisoned);
    assert_eq!(cache.opened(), 2);
}

/// A read stopped at the row cap is cancelled; a late cancel would hit the
/// next statement on that backend, so the connection is never reused.
#[tokio::test]
async fn an_abandoned_read_closes_its_connection() {
    let (cache, target, dsn) = cache_or_skip!("");
    let mut tx = cache.begin(&target).await.expect("begin");
    let abandoned = backend(&mut *tx).await;
    tx.query("SELECT generate_series(1, 20000)::int4 AS n", &[])
        .await
        .expect_err("over the row cap");
    tx.rollback().await.expect("rollback");
    assert_closed(&dsn, &abandoned).await;
    assert_ne!(statement_backend(&cache, &target).await, abandoned);
    assert_eq!(cache.opened(), 2);
}

/// A statement whose future is dropped mid-flight — a host-op timeout —
/// drops its transaction, which closes the connection rather than returning
/// it.
#[tokio::test]
async fn a_statement_dropped_mid_flight_closes_its_connection() {
    let (cache, target, dsn) = cache_or_skip!("");
    let mut tx = cache.begin(&target).await.expect("begin");
    let timed_out = backend(&mut *tx).await;
    let slow = tokio::time::timeout(
        Duration::from_millis(100),
        tx.exec("SELECT pg_catalog.pg_sleep(2)", &[]),
    )
    .await;
    assert!(slow.is_err(), "the statement outlived the timeout");
    drop(tx);
    assert_closed(&dsn, &timed_out).await;
    assert_ne!(statement_backend(&cache, &target).await, timed_out);
    assert_eq!(cache.opened(), 2);
}

// ── Session state does not outlive its statement ───────────────────────────

/// What one statement sets on its session — `search_path`, a parameter, a
/// custom setting, a temporary table, a held cursor, a session advisory lock,
/// a `LISTEN`, a role — is gone for the next statement on the same
/// connection.
#[tokio::test]
async fn session_state_does_not_reach_the_next_statement() {
    let (cache, target, _) = cache_or_skip!("");
    let mut tx = cache.begin(&target).await.expect("begin");
    let first = backend(&mut *tx).await;
    let search_path = scalar(&mut *tx, "SELECT current_setting('search_path') AS v").await;
    let work_mem = scalar(&mut *tx, "SELECT current_setting('work_mem') AS v").await;
    let superuser = scalar(
        &mut *tx,
        "SELECT rolsuper AS v FROM pg_catalog.pg_roles WHERE rolname = current_user",
    )
    .await;
    for sql in [
        "SET search_path = pg_catalog",
        "SET work_mem = '7MB'",
        "SELECT pg_catalog.set_config('oxy.leak', 'x', false)",
        "CREATE TEMP TABLE leak_t (id int4)",
        "DECLARE leak_c CURSOR WITH HOLD FOR SELECT 1",
        "SELECT pg_catalog.pg_advisory_lock(4711)",
        "LISTEN leak_channel",
    ] {
        tx.exec(sql, &[]).await.expect(sql);
    }
    // Only a superuser may take a role it is not a member of; a non-superuser
    // test database leaves `RESET ROLE` to the role check below.
    if superuser == json!(true) {
        tx.exec("SET ROLE pg_monitor", &[]).await.expect("set role");
    }
    tx.commit().await.expect("commit");

    let mut tx = cache.begin(&target).await.expect("begin");
    assert_eq!(backend(&mut *tx).await, first, "the same connection");
    let checks = [
        ("SELECT current_setting('search_path') AS v", search_path),
        ("SELECT current_setting('work_mem') AS v", work_mem),
        // Postgres keeps the name of a setting once made; it reads '' after
        // the reset, which the platform's readers `NULLIF` to NULL.
        (
            "SELECT NULLIF(current_setting('oxy.leak', true), '') IS NULL AS v",
            json!(true),
        ),
        (
            "SELECT pg_catalog.to_regclass('pg_temp.leak_t') IS NULL AS v",
            json!(true),
        ),
        (
            // By name: the portal this query reads through is listed too.
            "SELECT count(*)::int8 AS v FROM pg_catalog.pg_cursors WHERE name = 'leak_c'",
            json!(0),
        ),
        (
            "SELECT count(*)::int8 AS v FROM pg_catalog.pg_locks \
             WHERE locktype = 'advisory' AND pid = pg_backend_pid()",
            json!(0),
        ),
        (
            "SELECT count(*)::int8 AS v FROM pg_catalog.pg_listening_channels()",
            json!(0),
        ),
        ("SELECT current_user = session_user AS v", json!(true)),
    ];
    for (sql, want) in checks {
        assert_eq!(scalar(&mut *tx, sql).await, want, "{sql}");
    }
    tx.commit().await.expect("commit");
    assert_eq!(cache.opened(), 1);
}

/// A statement the app `PREPARE`d could take a name the driver uses next, so
/// its connection is closed rather than reset.
#[tokio::test]
async fn a_prepared_statement_closes_its_connection() {
    let (cache, target, dsn) = cache_or_skip!("");
    let mut tx = cache.begin(&target).await.expect("begin");
    let prepared = backend(&mut *tx).await;
    tx.exec("PREPARE leak_p AS SELECT 1", &[])
        .await
        .expect("prepare");
    tx.commit().await.expect("commit");
    assert_closed(&dsn, &prepared).await;

    let mut tx = cache.begin(&target).await.expect("begin");
    assert_ne!(backend(&mut *tx).await, prepared);
    let n = scalar(
        &mut *tx,
        "SELECT count(*)::int8 AS v FROM pg_catalog.pg_prepared_statements WHERE from_sql",
    )
    .await;
    assert_eq!(n, json!(0));
    tx.commit().await.expect("commit");
    assert_eq!(cache.opened(), 2);
}

/// `DEALLOCATE ALL` drops the type-lookup statements the driver keeps on the
/// connection, which would fail the next statement needing one; the reset
/// sees fewer of them than it last counted and closes the connection.
#[tokio::test]
async fn a_deallocate_closes_its_connection() {
    let (cache, target, dsn) = cache_or_skip!("");
    let kind = "tx_sessions_mood";
    let mut tx = cache.begin(&target).await.expect("begin");
    tx.exec(&format!("DROP TYPE IF EXISTS {kind}"), &[])
        .await
        .expect("drop type");
    tx.exec(&format!("CREATE TYPE {kind} AS ENUM ('calm', 'busy')"), &[])
        .await
        .expect("create type");
    tx.commit().await.expect("commit");

    // A column of a type the driver does not know makes it prepare its
    // type-lookup statements, which it keeps for the connection's life.
    let enum_read = format!("SELECT 'calm'::{kind}::text AS v, 'busy'::{kind} AS e");
    let mut tx = cache.begin(&target).await.expect("begin");
    let first = backend(&mut *tx).await;
    let _ = tx.query(&enum_read, &[]).await;
    tx.rollback().await.expect("rollback");

    let mut tx = cache.begin(&target).await.expect("begin");
    assert_eq!(backend(&mut *tx).await, first, "the lookups left it clean");
    tx.exec("DEALLOCATE ALL", &[]).await.expect("deallocate");
    tx.commit().await.expect("commit");
    assert_closed(&dsn, &first).await;

    let mut tx = cache.begin(&target).await.expect("begin");
    assert_ne!(backend(&mut *tx).await, first);
    let _ = tx.query(&enum_read, &[]).await;
    tx.rollback().await.expect("rollback");
    let mut tx = cache.begin(&target).await.expect("begin");
    tx.exec(&format!("DROP TYPE {kind}"), &[])
        .await
        .expect("drop type");
    tx.commit().await.expect("commit");
    assert_eq!(cache.opened(), 2);
}

/// A held session (`default_transaction_read_only` in its DSN) stays
/// read-only for the next statement even when a statement turned it off.
#[tokio::test]
async fn a_read_only_session_is_read_only_again_after_its_reset() {
    let (cache, target, _) = cache_or_skip!("-cdefault_transaction_read_only=on");
    let mut tx = cache.begin(&target).await.expect("begin");
    let first = backend(&mut *tx).await;
    tx.exec("SET default_transaction_read_only = off", &[])
        .await
        .expect("set");
    tx.exec("SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE", &[])
        .await
        .expect("set characteristics");
    tx.commit().await.expect("commit");

    let mut tx = cache.begin(&target).await.expect("begin");
    assert_eq!(backend(&mut *tx).await, first, "the same connection");
    let ro = scalar(
        &mut *tx,
        "SELECT current_setting('transaction_read_only') AS v",
    )
    .await;
    assert_eq!(ro, json!("on"));
    tx.exec("CREATE TABLE tx_sessions_ro_t (id int4)", &[])
        .await
        .expect_err("a read-only transaction refuses a write");
    let _ = tx.rollback().await;
}

/// A connection goes back only to a transaction for the byte-identical
/// target: the read-only DSN and the plain one never share.
#[tokio::test]
async fn a_connection_is_reused_only_for_its_exact_target() {
    let (cache, plain, dsn) = cache_or_skip!("");
    let held = SessionTarget::from_dsn(
        &dsn_string(&dsn, "-cdefault_transaction_read_only=on"),
        false,
    )
    .expect("held target");
    let a = statement_backend(&cache, &plain).await;
    let b = statement_backend(&cache, &held).await;
    assert_ne!(a, b);
    assert_eq!(statement_backend(&cache, &plain).await, a);
    assert_eq!(statement_backend(&cache, &held).await, b);
    assert_eq!(cache.opened(), 2);
    // A second cache — another invocation — shares nothing with this one.
    let other = Arc::new(TxSessionCache::default());
    let c = statement_backend(&other, &plain).await;
    assert_ne!(c, a);
}

// ── Concurrency ─────────────────────────────────────────────────────────────

/// A transaction begun while another is open never gets its connection: it
/// opens its own, so two statements never interleave on one session. At
/// most one connection per target is kept.
#[tokio::test]
async fn concurrent_statements_never_share_a_connection() {
    let (cache, target, _) = cache_or_skip!("");
    let mut one = cache.begin(&target).await.expect("begin one");
    let mut two = cache.begin(&target).await.expect("begin two");
    let (a, b) = (backend(&mut *one).await, backend(&mut *two).await);
    assert_ne!(a, b);
    one.exec("SELECT pg_catalog.set_config('oxy.mark', 'one', true)", &[])
        .await
        .expect("mark one");
    let seen = scalar(&mut *two, "SELECT current_setting('oxy.mark', true) AS v").await;
    assert_ne!(seen, json!("one"), "two does not see one's transaction");
    one.commit().await.expect("commit one");
    two.commit().await.expect("commit two");
    assert_eq!(cache.opened(), 2);

    // One of the two was kept; the other was closed when it came back.
    let mut three = cache.begin(&target).await.expect("begin three");
    let mut four = cache.begin(&target).await.expect("begin four");
    let (c, d) = (backend(&mut *three).await, backend(&mut *four).await);
    assert!(c == a || c == b, "three reused a kept connection");
    assert!(d != a && d != b, "four opened its own");
    three.commit().await.expect("commit three");
    four.commit().await.expect("commit four");
    assert_eq!(cache.opened(), 3);
}

/// Many statements at once, as `Promise.all` sends them: each sees only its
/// own transaction's setting.
#[tokio::test]
async fn simultaneous_statements_each_see_only_their_own_transaction() {
    let (cache, target, _) = cache_or_skip!("");
    let runs = (0..6).map(|i| {
        let (cache, target) = (cache.clone(), &target);
        async move {
            let mut tx = cache.begin(target).await.expect("begin");
            tx.exec(
                "SELECT pg_catalog.set_config('oxy.mark', $1, true)",
                &[json!(i.to_string())],
            )
            .await
            .expect("mark");
            let seen = scalar(&mut *tx, "SELECT current_setting('oxy.mark') AS v").await;
            tx.commit().await.expect("commit");
            (i, seen)
        }
    });
    for (i, seen) in futures::future::join_all(runs).await {
        assert_eq!(seen, json!(i.to_string()));
    }
    assert!(cache.opened() <= 6);
}

// ── Closed with its owner ───────────────────────────────────────────────────

#[tokio::test]
async fn closing_the_cache_closes_its_connections() {
    let (cache, target, dsn) = cache_or_skip!("");
    let kept = statement_backend(&cache, &target).await;
    let mut open = cache.begin(&target).await.expect("begin");
    let in_flight = backend(&mut *open).await;
    assert_eq!(in_flight, kept, "the kept connection");
    let mut other = cache.begin(&target).await.expect("begin");
    let idle = backend(&mut *other).await;
    other.commit().await.expect("commit");

    // The invocation ends with one transaction still open.
    cache.close();
    assert_closed(&dsn, &idle).await;
    open.commit()
        .await
        .expect("an open transaction still commits");
    assert_closed(&dsn, &in_flight).await;

    // Nothing is kept after the close.
    let after = statement_backend(&cache, &target).await;
    assert_closed(&dsn, &after).await;

    // Dropping a cache closes what it kept, too.
    let dropped = Arc::new(TxSessionCache::default());
    let kept = statement_backend(&dropped, &target).await;
    drop(dropped);
    assert_closed(&dsn, &kept).await;
}

/// `ctx.oltp.tx` keeps `begin_transaction`: a connection per transaction.
#[tokio::test]
async fn begin_transaction_still_connects_per_transaction() {
    let Some(dsn) = test_dsn().await else {
        eprintln!("skipping: Docker not available and OXY_TEST_POSTGRES_URL not set");
        return;
    };
    let c = PostgresConnector::from_dsn(&dsn_string(&dsn, ""), false).expect("connector");
    let mut tx = c.begin_transaction().await.expect("begin");
    let first = backend(&mut *tx).await;
    tx.commit().await.expect("commit");
    assert_closed(&dsn, &first).await;
    let mut tx = c.begin_transaction().await.expect("begin");
    assert_ne!(backend(&mut *tx).await, first);
    tx.commit().await.expect("commit");
}
