//! Integration tests for `PostgresTaskRouter` against a real Postgres.
//!
//! Mirrors the testcontainers setup in `integration_tests.rs` so the
//! suite runs out of the box with `cargo nextest run -p oxy-airconductor
//! --test integration -E 'test(router_test)'`.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agentic_core::task_router::TaskRouter;
use agentic_runtime::crud as run_crud;
use agentic_runtime::migration::RuntimeMigrator;
use oxy_airconductor::crud;
use oxy_airconductor::router::{PostgresTaskRouter, PostgresTaskRouterOptions};
use sea_orm::{Database, DatabaseConnection};

/// Spin up (or reuse) a Postgres testcontainer and return `(url, db)`.
pub(crate) async fn test_db() -> Option<(String, DatabaseConnection)> {
    let url = oxy_test_utils::containers::shared_db_url::<RuntimeMigrator>().await;

    let mut db = None;
    for attempt in 0..10 {
        match Database::connect(&url).await {
            Ok(conn) => {
                db = Some(conn);
                break;
            }
            Err(_) if attempt < 9 => {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            Err(e) => panic!("failed to connect to test database: {e}"),
        }
    }
    let db = db.unwrap();
    // Central then runtime (production order — see oxy_test_utils::migration).
    oxy_test_utils::migration::migrate_shared_test_db::<RuntimeMigrator>(&url, &db)
        .await
        .expect("shared migrations failed")
        .finish()
        .await;
    Some((url, db))
}

/// Wait until `router`'s listener has issued its `LISTEN`s, by emitting
/// health probes until one comes back. The listener subscribes to the task,
/// probe and run-event channels in one batch, so a received probe means the
/// task channel is listened too; a probe wakes no waiter. A condition, not a
/// fixed sleep: connection setup time grows with the load on the box, and a
/// NOTIFY sent before `LISTEN` is lost.
///
/// `since` scopes it to a connection: after a reconnect, pass a time taken
/// once the old connection was killed, and only a probe received after it
/// counts (receipt times are whole milliseconds, hence the 1ms slack).
async fn wait_until_listening(router: &PostgresTaskRouter, since: SystemTime) {
    let since = since - Duration::from_millis(1);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !router.last_probe_received_at().is_some_and(|t| t >= since) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "listener never issued LISTEN"
        );
        router.emit_health_probe().await;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Happy path: `notify_enqueued` wakes a parked `wait_for_task` well
/// inside the backstop timeout.
///
/// 500ms is generous slack on a 100ms backstop — anything close to 100ms
/// would mean the wake came from the timeout, not the notification.
/// We assert < 500ms which proves it came from NOTIFY.
#[tokio::test]
async fn notify_wakes_waiting_caller() {
    let Some((url, db)) = test_db().await else {
        return;
    };

    let factory = PostgresTaskRouter::password_factory_from_url(&url).expect("valid url");
    let (router, cancel) = PostgresTaskRouter::start(db, factory);

    // The very first `notify_enqueued` must not race ahead of `LISTEN`.
    wait_until_listening(&router, UNIX_EPOCH).await;

    // Poll the wait once so it has subscribed before NOTIFY fires: a
    // receiver sees only what is sent after it exists.
    let start = tokio::time::Instant::now();
    let wait = router.wait_for_task(&[], Duration::from_secs(5));
    tokio::pin!(wait);
    assert!(futures::poll!(&mut wait).is_pending());
    router.notify_enqueued(Some("io_bound")).await;
    wait.await;

    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_millis(500),
        "wake took {elapsed:?}, expected < 500ms (should come from NOTIFY, \
         not the 5s backstop)"
    );

    cancel.cancel();
}

/// Backstop path: with no notification, `wait_for_task` returns when
/// the timeout elapses — the trait contract for the "nothing happened"
/// case. Without this, a hung router could silently break the worker's
/// claim loop.
#[tokio::test]
async fn wait_returns_on_timeout_when_silent() {
    let Some((url, db)) = test_db().await else {
        return;
    };

    let factory = PostgresTaskRouter::password_factory_from_url(&url).expect("valid url");
    let (router, cancel) = PostgresTaskRouter::start(db, factory);
    tokio::time::sleep(Duration::from_millis(200)).await;

    let start = tokio::time::Instant::now();
    router.wait_for_task(&[], Duration::from_millis(150)).await;
    let elapsed = start.elapsed();
    assert!(
        elapsed >= Duration::from_millis(140) && elapsed < Duration::from_millis(500),
        "expected ~150ms backstop, got {elapsed:?}"
    );

    cancel.cancel();
}

/// Two routers + two waiters: a single `notify_enqueued` should wake
/// *every* waiter, not just one. This is the multi-instance shape —
/// each app process holds its own listener, all wake on every NOTIFY,
/// and `SKIP LOCKED` resolves who actually claims a row.
#[tokio::test]
async fn notify_wakes_every_listener() {
    let Some((url, db)) = test_db().await else {
        return;
    };
    let db2 = Database::connect(&url).await.unwrap();

    let factory_a = PostgresTaskRouter::password_factory_from_url(&url).expect("valid url");
    let factory_b = PostgresTaskRouter::password_factory_from_url(&url).expect("valid url");
    let (router_a, cancel_a) = PostgresTaskRouter::start(db, factory_a);
    let (router_b, cancel_b) = PostgresTaskRouter::start(db2, factory_b);
    wait_until_listening(&router_a, UNIX_EPOCH).await;
    wait_until_listening(&router_b, UNIX_EPOCH).await;

    // Build each waiter with its receiver already subscribed (polled once),
    // so the NOTIFY below cannot land before either is listening for it.
    let mut a_wait = Box::pin(router_a.wait_for_task(&[], Duration::from_secs(5)));
    let mut b_wait = Box::pin(router_b.wait_for_task(&[], Duration::from_secs(5)));
    let start = tokio::time::Instant::now();
    assert!(futures::poll!(&mut a_wait).is_pending());
    assert!(futures::poll!(&mut b_wait).is_pending());
    let waiter_a = async move {
        a_wait.await;
        start.elapsed()
    };
    let waiter_b = async move {
        b_wait.await;
        start.elapsed()
    };

    // Fire from router_a's pool — both A and B should hear it because
    // they both `LISTEN` on the same channel on the same Postgres.
    router_a.notify_enqueued(None).await;

    let (elapsed_a, elapsed_b) = tokio::join!(waiter_a, waiter_b);
    assert!(
        elapsed_a < Duration::from_millis(500),
        "router A waiter took {elapsed_a:?}"
    );
    assert!(
        elapsed_b < Duration::from_millis(500),
        "router B waiter took {elapsed_b:?}"
    );

    cancel_a.cancel();
    cancel_b.cancel();
}

/// Force-kill the listener's backend connection mid-flight, then
/// enqueue. The router should reconnect via its backoff loop and
/// resume delivering notifications. Validates that a Postgres
/// failover / `pg_terminate_backend` doesn't leave the router silent.
///
/// Strategy: every PG backend has a `pid` accessible via
/// `pg_backend_pid()`. We can't easily get the listener's pid from
/// outside, but we can broadcast a `pg_terminate_backend` against
/// every backend running a `LISTEN` for our channel. That kills the
/// listener; the reconnect loop should re-establish within a few
/// hundred ms, and the next enqueue should wake the parked waiter.
#[tokio::test]
async fn listener_recovers_from_terminated_backend() {
    use agentic_core::delegation::TaskSpec;
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};

    let Some((url, db)) = test_db().await else {
        return;
    };
    let factory = PostgresTaskRouter::password_factory_from_url(&url).expect("valid url");
    let (router, cancel) = PostgresTaskRouter::start(db.clone(), factory);
    // Let the listener establish before we yank it.
    wait_until_listening(&router, UNIX_EPOCH).await;

    // Kill any backend that has issued LISTEN oxy_task_enqueued.
    // `pg_stat_activity.query` is best-effort — different PG versions
    // record LISTEN differently — but `pg_listening_channels` is
    // session-scoped, so we have to match on what the activity view
    // exposes. Most pragmatic match: query text starts with 'LISTEN '.
    db.execute_raw(Statement::from_string(
        DatabaseBackend::Postgres,
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
         WHERE query LIKE 'LISTEN %' AND pid <> pg_backend_pid()"
            .to_string(),
    ))
    .await
    .expect("terminate listener backend");

    // Wait for the router's reconnect loop to LISTEN again, on the new
    // connection: only a probe received after the kill counts.
    wait_until_listening(&router, SystemTime::now()).await;

    // Now do an enqueue. If reconnection worked, the parked waiter
    // wakes within ~500ms; if not, we'd hit the 5s timeout.
    let run_id = format!("router-reconnect-{}", uuid::Uuid::new_v4());
    run_crud::insert_run(&db, &run_id, "test", None, "test", None, uuid::Uuid::nil())
        .await
        .expect("insert run");

    // Poll the wait once so it has subscribed before the trigger fires.
    let start = tokio::time::Instant::now();
    let wait = router.wait_for_task(&[], Duration::from_secs(5));
    tokio::pin!(wait);
    assert!(futures::poll!(&mut wait).is_pending());

    let spec = TaskSpec::Agent {
        agent_id: "test_agent".into(),
        question: "after reconnect".into(),
        extra: None,
    };
    crud::enqueue_task(
        &db,
        &run_id,
        &run_id,
        None,
        &spec,
        None,
        agentic_core::airconductor::TaskScope::Global,
    )
    .await
    .expect("enqueue task");

    wait.await;
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_millis(1500),
        "wake after listener-kill took {elapsed:?}; reconnect path \
         may not be re-establishing LISTEN"
    );

    cancel.cancel();
}

/// Probe emitted by a router round-trips through Postgres and lands
/// back in the same router's `last_probe_received_at`. Without this
/// the alert plumbing for "matcher pipeline silently broken" wouldn't
/// have a way to verify itself end-to-end.
#[tokio::test]
async fn emit_health_probe_round_trips_to_last_probe_received_at() {
    let Some((url, db)) = test_db().await else {
        return;
    };

    let factory = PostgresTaskRouter::password_factory_from_url(&url).expect("valid url");
    let (router, cancel) = PostgresTaskRouter::start(db, factory);

    assert!(
        router.last_probe_received_at().is_none(),
        "no probe should have been seen before we emit one"
    );

    // NOTIFY → listener → AtomicI64 store. A probe sent before the listener
    // has issued LISTEN is lost, and setup time varies with load, so keep
    // emitting until one lands rather than sleeping a fixed time first.
    wait_until_listening(&router, UNIX_EPOCH).await;

    cancel.cancel();
}

/// Two routers + one fires a probe → both record it. Same
/// fan-out-to-all-listeners property the task-enqueue notifications
/// have; covers the multi-instance shape where any instance's probe
/// proves the pipeline for every other instance.
#[tokio::test]
async fn health_probe_fans_out_to_every_listener() {
    use sea_orm::Database;
    let Some((url, db)) = test_db().await else {
        return;
    };
    let db2 = Database::connect(&url).await.unwrap();

    let factory_a = PostgresTaskRouter::password_factory_from_url(&url).expect("valid url");
    let factory_b = PostgresTaskRouter::password_factory_from_url(&url).expect("valid url");
    let (router_a, cancel_a) = PostgresTaskRouter::start(db, factory_a);
    let (router_b, cancel_b) = PostgresTaskRouter::start(db2, factory_b);
    // Both listeners up (each proven by a probe of its own), then a probe
    // only router A emits must reach both.
    wait_until_listening(&router_a, UNIX_EPOCH).await;
    wait_until_listening(&router_b, UNIX_EPOCH).await;
    let since = SystemTime::now() - Duration::from_millis(1);

    router_a.emit_health_probe().await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let seen = |r: &PostgresTaskRouter| r.last_probe_received_at().is_some_and(|t| t >= since);
    while !(seen(&router_a) && seen(&router_b)) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "a router missed A's probe: emitter {}, peer {}",
            seen(&router_a),
            seen(&router_b)
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    cancel_a.cancel();
    cancel_b.cancel();
}

/// Background task with a short `health_probe_interval` should
/// produce repeated probe receipts. Validates that the tick arm is
/// wired into the select! loop *and* survives multiple cycles (a
/// missing `MissedTickBehavior` setting or an accidentally-consumed
/// `&mut` would break the second fire).
#[tokio::test]
async fn background_task_fires_probes_on_interval() {
    use oxy_airconductor::background;

    let Some((url, db)) = test_db().await else {
        return;
    };
    let factory = PostgresTaskRouter::password_factory_from_url(&url).expect("valid url");
    let (router, listener_cancel) = PostgresTaskRouter::start(db.clone(), factory);
    wait_until_listening(&router, UNIX_EPOCH).await;

    let router_trait: Arc<dyn TaskRouter> = router.clone();
    let bg_cancel = background::start_with_options(
        db,
        router_trait,
        background::BackgroundJobsOptions {
            // Reaper interval doesn't matter for this test; pick a
            // value that won't fire during the window.
            reaper_interval: Duration::from_secs(60),
            health_probe_interval: Duration::from_millis(150),
            ..background::BackgroundJobsOptions::default()
        },
        crate::dead_letter_ports(),
    );

    // Two probe receipts after the task started, each later than the last
    // — proves the tick keeps firing, not just the first one. Waited for by
    // condition, with a deadline far past the 150ms interval.
    let started = SystemTime::now() - Duration::from_millis(1);
    let next_after = |after: SystemTime| {
        let router = Arc::clone(&router);
        async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(t) = router.last_probe_received_at().filter(|t| *t > after) {
                    return t;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "no probe after {after:?}"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    };
    let first = next_after(started).await;
    let second = next_after(first).await;
    assert!(
        second > first,
        "second probe timestamp ({second:?}) should advance past first ({first:?})"
    );

    bg_cancel.cancel();
    listener_cancel.cancel();
}

/// Keepalive sanity check. With a 100ms keepalive interval, the
/// listener should issue several `SELECT 1` pings during a 600ms
/// idle window without the connection being dropped — proving the
/// keepalive path runs without panicking, doesn't trip the
/// reconnect loop on its own success, and survives multiple cycles
/// of activity (which it would not if we forgot to handle the
/// MissedTickBehavior or accidentally cancelled the keepalive arm).
#[tokio::test]
async fn listener_keepalive_runs_silently_when_healthy() {
    use agentic_core::delegation::TaskSpec;
    let Some((url, db)) = test_db().await else {
        return;
    };

    let factory = PostgresTaskRouter::password_factory_from_url(&url).expect("valid url");
    let options = PostgresTaskRouterOptions {
        keepalive_interval: Duration::from_millis(100),
        ..Default::default()
    };
    let (router, cancel) = PostgresTaskRouter::start_with_options(db.clone(), factory, options);
    // Let the listener establish, then let several keepalive ticks fire:
    // the idle time is what this test exercises.
    wait_until_listening(&router, UNIX_EPOCH).await;
    tokio::time::sleep(Duration::from_millis(600)).await;

    // After all that idle time + keepalive activity, the listener must
    // still be functional: a fresh enqueue should wake a parked waiter.
    // If keepalive had killed or detached the connection, the wake
    // would only happen via the 5s backstop.
    let run_id = format!("router-keepalive-{}", uuid::Uuid::new_v4());
    run_crud::insert_run(&db, &run_id, "test", None, "test", None, uuid::Uuid::nil())
        .await
        .expect("insert run");

    // Poll the wait once so it has subscribed before the trigger fires.
    let start = tokio::time::Instant::now();
    let wait = router.wait_for_task(&[], Duration::from_secs(5));
    tokio::pin!(wait);
    assert!(futures::poll!(&mut wait).is_pending());

    let spec = TaskSpec::Agent {
        agent_id: "test_agent".into(),
        question: "after keepalive cycles".into(),
        extra: None,
    };
    crud::enqueue_task(
        &db,
        &run_id,
        &run_id,
        None,
        &spec,
        None,
        agentic_core::airconductor::TaskScope::Global,
    )
    .await
    .expect("enqueue task");

    wait.await;
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_millis(500),
        "wake after several keepalive cycles took {elapsed:?}; \
         keepalive may have broken the listener"
    );

    cancel.cancel();
}

/// End-to-end: a real `enqueue_task` (no manual `notify_enqueued` call)
/// should wake a parked router via the SQL trigger installed in the
/// `AddTaskQueueNotifyTrigger` migration. This is the production path —
/// the trigger fires automatically, the Rust side doesn't have to
/// remember to call NOTIFY at every enqueue site.
#[tokio::test]
async fn enqueue_task_wakes_via_trigger() {
    use agentic_core::delegation::TaskSpec;
    let Some((url, db)) = test_db().await else {
        return;
    };

    let factory = PostgresTaskRouter::password_factory_from_url(&url).expect("valid url");
    let (router, cancel) = PostgresTaskRouter::start(db.clone(), factory);
    wait_until_listening(&router, UNIX_EPOCH).await;

    // Insert a parent run row first (FK target for the task queue).
    let run_id = format!("router-trigger-{}", uuid::Uuid::new_v4());
    run_crud::insert_run(&db, &run_id, "test", None, "test", None, uuid::Uuid::nil())
        .await
        .expect("insert run");

    // Poll the wait once so it has subscribed before the trigger fires.
    let start = tokio::time::Instant::now();
    let wait = router.wait_for_task(&[], Duration::from_secs(5));
    tokio::pin!(wait);
    assert!(futures::poll!(&mut wait).is_pending());

    // Now enqueue a task. We do NOT call `router.notify_enqueued`;
    // the SQL trigger should fire `pg_notify` itself.
    let spec = TaskSpec::Agent {
        agent_id: "test_agent".into(),
        question: "hello".into(),
        extra: None,
    };
    crud::enqueue_task(
        &db,
        &run_id,
        &run_id,
        None,
        &spec,
        None,
        agentic_core::airconductor::TaskScope::Global,
    )
    .await
    .expect("enqueue task");

    wait.await;
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_millis(500),
        "wake took {elapsed:?}, expected < 500ms via SQL trigger \
         (got the 5s backstop — trigger not firing?)"
    );

    cancel.cancel();
}
