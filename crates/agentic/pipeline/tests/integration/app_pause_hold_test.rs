//! An operator's pause of a whole app (`apps.functions_paused`) and the org's
//! functions kill switch (`pause_app_functions`) hold the app's queued runs,
//! as a function pause does (`internal-docs/2026-12-21-app-task-groups-design.md`
//! §3.2, "The app and org pauses"). The app pause is mirrored as the console's
//! write mirrors it (`function_hold::sync` with a pause of `APP_KEY`), the org
//! pause as the reconcile does (`function_hold::org_hold`); the runs are queued
//! through the real seed and cron fire; the latency worker passes over the held
//! ones, and once the pause lifts it starts them. A lift with a discard drops
//! exactly the runs the lift would have started
//! (`oxy_airconductor::crud::cancel_held_runs`, `function_hold::end_discarded`).
//!
//! Run:
//!   cargo nextest run -p agentic-pipeline --test integration -E 'test(app_pause_hold_test)'

use agentic_runtime::function_hold::{
    APP_KEY, APP_SCOPE, FunctionPause, ORG_SCOPE, end_discarded, holds, org_hold, org_release, sync,
};
use agentic_runtime::function_schedule::Fire;
use oxy_airconductor::crud as queue_crud;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, FromQueryResult, Statement};
use uuid::Uuid;

use crate::automation_recovery_test::test_db;
use crate::function_pause_hold_test::{
    assert_held, fire_as, mirrored, pending, queue_run, queued, runs_of_schedule, schedule_of,
    sorted,
};
use crate::function_retries_test::{Flaky, latency_pass_with_state, settle};

/// The app-level pause as the console stores it: function `*`.
fn app_pause() -> FunctionPause {
    FunctionPause {
        function: APP_KEY.to_string(),
        cron_only: false,
        reason: "posting duplicates".into(),
        paused_by: "ana@oxy.tech".into(),
        paused_at: chrono::Utc::now(),
        until: None,
    }
}

fn function_pause(function: &str) -> FunctionPause {
    FunctionPause {
        function: function.to_string(),
        ..app_pause()
    }
}

#[derive(Debug, FromQueryResult)]
struct Ended {
    task_status: Option<String>,
    error_message: Option<String>,
}

async fn run_row(db: &DatabaseConnection, run: &str) -> Ended {
    Ended::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT task_status, error_message FROM agentic_runs WHERE id = $1",
        [run.into()],
    ))
    .one(db)
    .await
    .unwrap()
    .expect("run row")
}

async fn queue_status(db: &DatabaseConnection, run: &str) -> String {
    queue_crud::get_queue_entry(db, run)
        .await
        .unwrap()
        .expect("queue row")
        .queue_status
}

/// A pause of app A holds every queued run of A: each function, each
/// environment, a cron fire and its Run now. App B in the same workspace runs.
/// A paused app's cron keeps one fire waiting. Resuming starts the backlog on
/// the next pass, each run once.
#[tokio::test(flavor = "multi_thread")]
async fn an_app_pause_holds_every_run_of_the_app_until_it_is_resumed() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let ws = Uuid::new_v4();
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    let s = schedule_of(&db, ws, a, "refresh").await;
    sync(&db, &a.to_string(), &[app_pause()]).await.unwrap();
    assert_eq!(
        mirrored(&db, a).await,
        vec![(APP_SCOPE.to_string(), a.to_string())]
    );

    let a_prod = queue_run(&db, ws, a, "refresh", None).await;
    let a_dev = queue_run(&db, ws, a, "sync", Some("dev-tay")).await;
    let a_cron = queued(fire_as(&db, &s, "scheduled").await);
    assert_eq!(
        fire_as(&db, &s, "scheduled").await,
        Fire::Waiting(a_cron.clone()),
        "a paused app's cron keeps one fire waiting"
    );
    assert_eq!(
        fire_as(&db, &s, "manual").await,
        Fire::Waiting(a_cron.clone()),
        "the app pause holds the schedule's Run now too, so it joins the waiting fire"
    );
    assert_eq!(runs_of_schedule(&db, &s.id).await, 1);
    assert!(
        holds(&db, &a.to_string(), "anything", None).await.unwrap(),
        "the cron fire's test sees the app pause"
    );
    let b_prod = queue_run(&db, ws, b, "refresh", None).await;
    assert_eq!(pending(&db, ws).await, vec![b_prod.clone()]);

    let function = Flaky::new(0);
    let state = std::sync::Arc::new(agentic_runtime::state::RuntimeState::telling_nobody());
    latency_pass_with_state(&db, ws, &function, state.clone()).await;
    let ended = settle(&db, &b_prod).await;
    assert_eq!(ended.task_status.as_deref(), Some("done"));
    for run in [&a_prod, &a_dev, &a_cron] {
        assert_held(&db, &function, run).await;
    }

    sync(&db, &a.to_string(), &[]).await.unwrap();
    assert!(mirrored(&db, a).await.is_empty());
    assert_eq!(
        pending(&db, ws).await,
        sorted(vec![a_prod.clone(), a_dev.clone(), a_cron.clone()])
    );
    latency_pass_with_state(&db, ws, &function, state).await;
    for run in [&a_prod, &a_dev, &a_cron] {
        let ended = settle(&db, run).await;
        assert_eq!(ended.task_status.as_deref(), Some("done"), "{run}");
        assert_eq!(function.starts(run), 1, "{run}");
    }
}

/// The org's switch holds each app it has a row for, and nothing else; its
/// rows are not the app's own, so the console's rewrite of the app's pauses
/// leaves them. Releasing the row starts the app's runs.
#[tokio::test(flavor = "multi_thread")]
async fn an_org_pause_holds_the_apps_it_names_and_survives_the_apps_own_writes() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let ws = Uuid::new_v4();
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    assert!(
        org_hold(
            &db,
            &a.to_string(),
            "org paused",
            "flag:pause_app_functions"
        )
        .await
        .unwrap()
    );
    assert!(
        !org_hold(
            &db,
            &a.to_string(),
            "org paused",
            "flag:pause_app_functions"
        )
        .await
        .unwrap(),
        "holding twice writes nothing"
    );
    let a_run = queue_run(&db, ws, a, "refresh", Some("dev-tay")).await;
    let b_run = queue_run(&db, ws, b, "refresh", None).await;
    assert_eq!(pending(&db, ws).await, vec![b_run.clone()]);

    // The console resuming the app's own pauses does not lift the org's.
    sync(&db, &a.to_string(), &[]).await.unwrap();
    assert_eq!(
        mirrored(&db, a).await,
        vec![(ORG_SCOPE.to_string(), a.to_string())]
    );
    assert!(!pending(&db, ws).await.contains(&a_run));

    assert!(org_release(&db, &a.to_string()).await.unwrap());
    assert_eq!(pending(&db, ws).await, sorted(vec![a_run, b_run]));
}

/// Mark `run`'s queue row claimed by a live worker, as a lease would.
async fn claim(db: &DatabaseConnection, run: &str) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_task_queue SET queue_status = 'claimed', worker_id = 'w', \
                claimed_at = now(), last_heartbeat = now() \
         WHERE root_task_id = $1",
        [run.into()],
    ))
    .await
    .unwrap();
}

/// Each run ended `cancelled` with `reason`, its queue row cancelled.
async fn assert_discarded(db: &DatabaseConnection, runs: &[&String], reason: &str) {
    for run in runs {
        let ended = run_row(db, run).await;
        assert_eq!(ended.task_status.as_deref(), Some("cancelled"), "{run}");
        assert_eq!(ended.error_message.as_deref(), Some(reason), "{run}");
        assert_eq!(queue_status(db, run).await, "cancelled", "{run}");
    }
}

/// Each run is untouched: its queue row as `status` says, the run not ended.
async fn assert_untouched(db: &DatabaseConnection, runs: &[(&String, &str)]) {
    for (run, status) in runs {
        assert_eq!(queue_status(db, run).await, *status, "{run}");
        let ended = run_row(db, run).await;
        assert_ne!(ended.task_status.as_deref(), Some("cancelled"), "{run}");
    }
}

/// App C is paused by the app and by its org: a run of it, queued.
async fn doubly_held(db: &DatabaseConnection, ws: Uuid, c: Uuid) -> String {
    sync(db, &c.to_string(), &[app_pause()]).await.unwrap();
    org_hold(db, &c.to_string(), "org paused", "flag:pause_app_functions")
        .await
        .unwrap();
    queue_run(db, ws, c, "refresh", None).await
}

/// What a discard is tried on: app A paused as a whole and its `sync` on its
/// own, with runs queued in two environments, a cron fire, a run of `sync`
/// and a claimed one; app B running; app C paused by the app and its org.
struct Discard {
    ws: Uuid,
    a: Uuid,
    c: Uuid,
    schedule: agentic_runtime::entity::schedule::Model,
    dropped: [String; 3],
    function_held: String,
    claimed: String,
    other_app: String,
    org_held: String,
}

const DISCARDED: &str = "discarded: queued while the app's functions were paused (by ana@oxy.tech)";

impl Discard {
    async fn set_up(db: &DatabaseConnection) -> Self {
        let ws = Uuid::new_v4();
        let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let schedule = schedule_of(db, ws, a, "refresh").await;
        sync(db, &a.to_string(), &[app_pause(), function_pause("sync")])
            .await
            .unwrap();
        let dropped = [
            queue_run(db, ws, a, "refresh", None).await,
            queue_run(db, ws, a, "refresh", Some("dev-tay")).await,
            queued(fire_as(db, &schedule, "scheduled").await),
        ];
        let claimed = queue_run(db, ws, a, "export", None).await;
        claim(db, &claimed).await;
        Self {
            function_held: queue_run(db, ws, a, "sync", None).await,
            other_app: queue_run(db, ws, b, "refresh", None).await,
            // Dropping C's app pause leaves its runs to the org.
            org_held: doubly_held(db, ws, c).await,
            ws,
            a,
            c,
            schedule,
            dropped,
            claimed,
        }
    }

    /// Lift A's app pause with a discard, and try one on C's: what each dropped.
    async fn lift(&self, db: &DatabaseConnection) -> (Vec<String>, Vec<String>) {
        let txn = sea_orm::TransactionTrait::begin(db).await.unwrap();
        let dropped = queue_crud::cancel_held_runs(&txn, APP_SCOPE, &self.a.to_string())
            .await
            .unwrap();
        end_discarded(&txn, &dropped, DISCARDED).await.unwrap();
        sync(&txn, &self.a.to_string(), &[function_pause("sync")])
            .await
            .unwrap();
        let c_dropped = queue_crud::cancel_held_runs(&txn, APP_SCOPE, &self.c.to_string())
            .await
            .unwrap();
        txn.commit().await.unwrap();
        (dropped, c_dropped)
    }

    /// Nothing dropped starts: the pass sees only B's run (A's `sync` is
    /// still held by its own pause, C's by the org).
    async fn assert_none_starts(&self, db: &DatabaseConnection) {
        assert_eq!(pending(db, self.ws).await, vec![self.other_app.clone()]);
        let function = Flaky::new(0);
        let state = std::sync::Arc::new(agentic_runtime::state::RuntimeState::telling_nobody());
        latency_pass_with_state(db, self.ws, &function, state).await;
        settle(db, &self.other_app).await;
        for run in &self.dropped {
            assert_eq!(function.starts(run), 0, "{run}");
        }
    }

    /// The dropped fire's key is free: paused again, a fire queues one.
    async fn assert_fire_key_free(&self, db: &DatabaseConnection) {
        sync(db, &self.a.to_string(), &[app_pause()]).await.unwrap();
        let again = queued(fire_as(db, &self.schedule, "scheduled").await);
        assert_ne!(again, self.dropped[2]);
    }

    async fn tear_down(&self, db: &DatabaseConnection) {
        sync(db, &self.a.to_string(), &[]).await.unwrap();
        sync(db, &self.c.to_string(), &[]).await.unwrap();
        org_release(db, &self.c.to_string()).await.unwrap();
    }
}

/// A lift with a discard drops what the lift would have started, and only
/// that: not a run another pause still holds (the function's own pause, the
/// org's switch), not a run of another app, not a run that is claimed. Each
/// dropped run ends `cancelled` with the reason, its queue row cancelled, and
/// it never starts. With the cron's waiting fire dropped, its key is free:
/// the next fire while still held queues one again.
#[tokio::test(flavor = "multi_thread")]
async fn a_discard_drops_only_what_the_lift_would_start() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let t = Discard::set_up(&db).await;
    let (dropped, c_dropped) = t.lift(&db).await;

    assert_eq!(sorted(dropped), sorted(t.dropped.to_vec()));
    assert!(c_dropped.is_empty(), "the org still holds C's run");
    let gone: Vec<&String> = t.dropped.iter().collect();
    assert_discarded(&db, &gone, DISCARDED).await;
    let kept = [
        (&t.function_held, "queued"),
        (&t.claimed, "claimed"),
        (&t.other_app, "queued"),
        (&t.org_held, "queued"),
    ];
    assert_untouched(&db, &kept).await;
    t.assert_none_starts(&db).await;
    t.assert_fire_key_free(&db).await;
    t.tear_down(&db).await;
}
