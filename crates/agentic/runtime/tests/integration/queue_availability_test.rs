//! After a database outage, silence is not a dead worker
//! (`oxy_airconductor::crud::availability`): the reaper and the run-lease
//! check count a claim's silence from when the database came back, so each
//! claim has its visibility timeout again, and each lease its TTL.
//!
//! On a scratch database of its own: the clock is one row every reaper in a
//! database reads, so moving it in the shared one would hold the other
//! modules' reapers.
//!
//! Run:
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(queue_availability_test)'

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskSpec;
use agentic_runtime::crud;
use agentic_runtime::migration::RuntimeMigrator;
use oxy_airconductor::crud as queue_crud;
use sea_orm::{ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement};
use sea_orm_migration::MigratorTrait;
use uuid::Uuid;

use crate::db_support::{test_db, test_db_url};
use crate::root_task_id_migration_test::{exec, scratch_db};

fn spec() -> TaskSpec {
    TaskSpec::Agent {
        agent_id: "test-agent".into(),
        question: "q".into(),
        extra: None,
    }
}

/// A root run with one task claimed an hour ago and silent since.
/// `on_last_claim` spends its crash budget, so a reap dead-letters it.
async fn silent_claim(db: &DatabaseConnection, on_last_claim: bool) -> String {
    let run = format!("avail-{}", Uuid::new_v4().simple());
    crud::insert_run(db, &run, "Q", None, "workflow", None, Uuid::nil())
        .await
        .unwrap();
    queue_crud::enqueue_task(db, &run, &run, None, &spec(), None, TaskScope::Global)
        .await
        .unwrap();
    queue_crud::claim_task_under_root(db, "worker-that-went-silent", &run)
        .await
        .unwrap()
        .expect("the task is claimable");
    let budget = if on_last_claim {
        ", claim_count = max_claims"
    } else {
        ""
    };
    exec(
        db,
        &format!(
            "UPDATE agentic_task_queue \
             SET last_heartbeat = now() - interval '1 hour'{budget} WHERE task_id = '{run}'"
        ),
    )
    .await;
    run
}

/// A running root whose driver's lease lapsed an hour ago, with no queue row.
async fn lapsed_lease(db: &DatabaseConnection) -> String {
    let run = format!("avail-lease-{}", Uuid::new_v4().simple());
    crud::insert_run(db, &run, "Q", None, "workflow", None, Uuid::nil())
        .await
        .unwrap();
    exec(
        db,
        &format!(
            "UPDATE agentic_runs \
             SET task_status = 'running', driver_id = 'driver-that-went-silent', \
                 driver_heartbeat_at = now() - interval '1 hour', \
                 updated_at = now() - interval '1 hour' \
             WHERE id = '{run}'"
        ),
    )
    .await;
    run
}

async fn status_of(db: &DatabaseConnection, task_id: &str) -> String {
    db.query_one_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT queue_status FROM agentic_task_queue WHERE task_id = $1",
        [task_id.into()],
    ))
    .await
    .unwrap()
    .expect("the queue row exists")
    .try_get("", "queue_status")
    .unwrap()
}

async fn stuck(db: &DatabaseConnection) -> Vec<String> {
    queue_crud::find_stuck_runs(db, 1, None)
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.run_id)
        .collect()
}

/// Move the clock: the database came back `secs` ago.
async fn came_back(db: &DatabaseConnection, secs: i64) {
    exec(
        db,
        &format!(
            "UPDATE agentic_queue_clock SET available_since = now() - interval '{secs} seconds'"
        ),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn silence_counts_from_when_the_database_came_back() {
    let (Some(admin), Some(url)) = (test_db().await, test_db_url().await) else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (name, scratch_url) = scratch_db(&admin, &url).await;
    let db = Database::connect(&scratch_url).await.unwrap();
    RuntimeMigrator::up(&db, None).await.unwrap();

    let retried = silent_claim(&db, false).await;
    let exhausted = silent_claim(&db, true).await;
    let leased = lapsed_lease(&db).await;

    // An outage has just ended: every claim is silent because nobody could
    // write a heartbeat, and their workers may all be alive.
    queue_crud::availability::mark_recovered(&db).await.unwrap();
    let held = queue_crud::reap_stale_tasks(&db, &crate::dead_letter_ports())
        .await
        .unwrap();
    assert_eq!(
        held.total(),
        0,
        "nothing is reaped on the database's return"
    );
    assert_eq!(status_of(&db, &retried).await, "claimed");
    assert_eq!(status_of(&db, &exhausted).await, "claimed");
    assert!(
        !stuck(&db).await.contains(&leased),
        "a lease nobody could renew is not a dead driver's"
    );

    // Short of a visibility timeout (60 s) since the return: still held.
    came_back(&db, 55).await;
    let held = queue_crud::reap_stale_tasks(&db, &crate::dead_letter_ports())
        .await
        .unwrap();
    assert_eq!(held.total(), 0, "a claim has its whole timeout again");

    // A visibility timeout has passed and the claims are still silent: their
    // workers are dead. The lease has a longer TTL (90 s) and is still held.
    came_back(&db, 61).await;
    let reaped = queue_crud::reap_stale_tasks(&db, &crate::dead_letter_ports())
        .await
        .unwrap();
    assert_eq!((reaped.requeued, reaped.dead_lettered), (1, 1));
    assert_eq!(status_of(&db, &retried).await, "queued");
    assert_eq!(status_of(&db, &exhausted).await, "dead");
    assert!(!stuck(&db).await.contains(&leased));

    came_back(
        &db,
        agentic_core::airconductor::DRIVER_LEASE_TTL_SECS as i64 + 1,
    )
    .await;
    assert!(stuck(&db).await.contains(&leased));

    drop(db);
    exec(&admin, &format!("DROP DATABASE \"{name}\" WITH (FORCE)")).await;
}
