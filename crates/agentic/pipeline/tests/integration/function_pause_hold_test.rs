//! An operator's pause of one app function holds its queued runs
//! (`internal-docs/2026-12-21-app-task-groups-design.md` §3.2, "The staff
//! function pause", PR 2c). The pause is mirrored as the console's write
//! mirrors it (`agentic_runtime::function_hold::sync`); the runs are queued
//! through the real seed and cron fire; the latency worker passes over the
//! held ones without claiming them, and once the pause lifts it starts them.
//!
//! Run:
//!   cargo nextest run -p agentic-pipeline --test integration -E 'test(function_pause_hold_test)'

use agentic_runtime::app_function_queue::{AppFunctionJob, enqueue_app_function_job_in};
use agentic_runtime::entity::schedule;
use agentic_runtime::function_hold::{FunctionPause, sync};
use agentic_runtime::function_schedule::{Fire, fire};
use oxy_airconductor::crud as queue_crud;
use oxy_airconductor::task_queue::DurableTaskQueue;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use uuid::Uuid;

use crate::automation_recovery_test::test_db;
use crate::function_retries_test::{Flaky, latency_pass_with_state, settle};

/// Queue one run of `app`'s `function` as Run now does, in `environment`
/// (`None` is production).
pub(crate) async fn queue_run(
    db: &DatabaseConnection,
    ws: Uuid,
    app: Uuid,
    function: &str,
    environment: Option<&str>,
) -> String {
    let app = app.to_string();
    enqueue_app_function_job_in(
        db,
        &DurableTaskQueue,
        AppFunctionJob {
            app_id: &app,
            function_name: function,
            workspace_id: ws,
            policy: None,
            trigger: "manual",
            input: None,
            traceparent: None,
            concurrency: None,
        },
        environment,
    )
    .await
    .expect("queue the run")
}

/// A production schedule of `app`'s `function`.
pub(crate) async fn schedule_of(
    db: &DatabaseConnection,
    ws: Uuid,
    app: Uuid,
    function: &str,
) -> schedule::Model {
    use agentic_pipeline::scheduler::{ScheduleInput, create_schedule};
    create_schedule(
        db,
        ws,
        ScheduleInput {
            name: format!("fn:{app}/{function}"),
            target_kind: "function".into(),
            target_ref: format!("{app}/{function}"),
            question: None,
            variables: None,
            cron_expr: "*/5 * * * *".into(),
            timezone: "UTC".into(),
            enabled: true,
        },
    )
    .await
    .expect("create schedule")
}

/// Fire `s` as the tick does (`scheduled`) or as its Run now does (`manual`).
pub(crate) async fn fire_as(db: &DatabaseConnection, s: &schedule::Model, trigger: &str) -> Fire {
    fire(db, &DurableTaskQueue, s, trigger)
        .await
        .expect("fire the schedule")
}

pub(crate) fn queued(fired: Fire) -> String {
    match fired {
        Fire::Queued(run) => run,
        Fire::Waiting(run) => panic!("expected a new run, joined {run}"),
    }
}

/// A pause as the console stores it: by an operator, now, with `until`.
fn pause(function: &str, cron_only: bool, until_secs: Option<i64>) -> FunctionPause {
    let now = chrono::Utc::now();
    FunctionPause {
        function: function.to_string(),
        cron_only,
        reason: "bad feed".into(),
        paused_by: "ana@oxy.tech".into(),
        paused_at: now,
        until: until_secs.map(|s| now + chrono::Duration::seconds(s)),
    }
}

pub(crate) async fn pending(db: &DatabaseConnection, ws: Uuid) -> Vec<String> {
    let mut ids: Vec<String> = queue_crud::find_pending_global_runs(db, Some(ws))
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.run_id)
        .collect();
    ids.sort();
    ids
}

pub(crate) fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids
}

/// The queue rows `sync` left for `app`: `(scope, target)`.
pub(crate) async fn mirrored(db: &DatabaseConnection, app: Uuid) -> Vec<(String, String)> {
    #[derive(sea_orm::FromQueryResult)]
    struct Row {
        scope: String,
        target: String,
    }
    use sea_orm::FromQueryResult;
    Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT scope, target FROM agentic_queue_pauses \
         WHERE split_part(target, '/', 1) = $1 ORDER BY scope, target",
        [app.to_string().into()],
    ))
    .all(db)
    .await
    .unwrap()
    .into_iter()
    .map(|r| (r.scope, r.target))
    .collect()
}

/// Held: still queued, never claimed, no attempt spent, never started.
pub(crate) async fn assert_held(db: &DatabaseConnection, function: &Flaky, run: &str) {
    assert_eq!(function.starts(run), 0, "held: {run}");
    let row = queue_crud::get_queue_entry(db, run)
        .await
        .unwrap()
        .expect("queue row");
    assert_eq!(row.queue_status, "queued", "{run}");
    assert_eq!(
        row.claim_count, 0,
        "never claimed, so no claim spent: {run}"
    );
    assert_eq!(row.retry_attempt, 0, "no attempt spent: {run}");
}

/// A pause of app A's `refresh` holds its Run now in production and in a
/// sandbox, and its cron fire: the pause is the app's, so every environment.
/// It holds nothing else: not A's `sync`, not B's `refresh` in the same
/// workspace. The held runs are never claimed, so they spend no claim and no
/// attempt; resuming starts them on the next pass.
#[tokio::test(flavor = "multi_thread")]
async fn a_paused_function_starts_nothing_until_it_is_resumed() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let ws = Uuid::new_v4();
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    let a_prod = queue_run(&db, ws, a, "refresh", None).await;
    let a_dev = queue_run(&db, ws, a, "refresh", Some("dev-tay")).await;
    let a_cron = queued(fire_as(&db, &schedule_of(&db, ws, a, "refresh").await, "scheduled").await);
    let a_sync = queue_run(&db, ws, a, "sync", None).await;
    let b_prod = queue_run(&db, ws, b, "refresh", None).await;

    sync(&db, &a.to_string(), &[pause("refresh", false, None)])
        .await
        .unwrap();
    assert_eq!(
        pending(&db, ws).await,
        sorted(vec![a_sync.clone(), b_prod.clone()]),
        "the pause takes A's refresh out of the selection, in every environment, and only it"
    );

    let function = Flaky::new(0);
    let state = std::sync::Arc::new(agentic_runtime::state::RuntimeState::telling_nobody());
    latency_pass_with_state(&db, ws, &function, state.clone()).await;
    for run in [&a_sync, &b_prod] {
        let ended = settle(&db, run).await;
        assert_eq!(ended.task_status.as_deref(), Some("done"), "{run}");
        assert_eq!(function.starts(run), 1, "{run}");
    }
    for run in [&a_prod, &a_dev, &a_cron] {
        assert_held(&db, &function, run).await;
    }

    // Resuming is the console writing the map without the pause.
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
        assert_eq!(
            function.starts(run),
            1,
            "started once, on its first claim: {run}"
        );
    }
}

/// A pause of the function's cron fires (the console's scope `schedule`)
/// holds a cron fire and nothing a person or the app started: not Run now,
/// and not the schedule's own Run now (`manual`).
#[tokio::test(flavor = "multi_thread")]
async fn a_cron_only_pause_holds_cron_fires_and_nothing_else() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (ws, app) = (Uuid::new_v4(), Uuid::new_v4());
    sync(&db, &app.to_string(), &[pause("refresh", true, None)])
        .await
        .unwrap();
    assert_eq!(
        mirrored(&db, app).await,
        vec![(
            "app_function_schedule".to_string(),
            format!("{app}/refresh")
        )]
    );
    let s = schedule_of(&db, ws, app, "refresh").await;
    let cron = queued(fire_as(&db, &s, "scheduled").await);
    let schedule_run_now = queued(fire_as(&db, &s, "manual").await);
    let run_now = queue_run(&db, ws, app, "refresh", None).await;
    assert_eq!(
        pending(&db, ws).await,
        sorted(vec![schedule_run_now, run_now]),
        "only the cron fire is held"
    );
    assert!(!pending(&db, ws).await.contains(&cron));
    sync(&db, &app.to_string(), &[]).await.unwrap();
}

/// A pause whose `until` has passed holds nothing, as a staff pause: the
/// queue's copy carries the console's `until` as `expires_at`.
#[tokio::test(flavor = "multi_thread")]
async fn a_function_pause_lifts_by_itself_at_its_until() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (ws, app) = (Uuid::new_v4(), Uuid::new_v4());
    let run = queue_run(&db, ws, app, "refresh", None).await;
    sync(
        &db,
        &app.to_string(),
        &[pause("refresh", false, Some(3600))],
    )
    .await
    .unwrap();
    assert!(pending(&db, ws).await.is_empty());
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_queue_pauses SET expires_at = now() - interval '1 second' \
         WHERE target = $1",
        [format!("{app}/refresh").into()],
    ))
    .await
    .unwrap();
    assert_eq!(pending(&db, ws).await, vec![run]);
    sync(&db, &app.to_string(), &[]).await.unwrap();
}

/// A cron of a paused function leaves one run waiting, not one per fire: the
/// next fire joins it (`Fire::Waiting`) and no second run row is written.
/// Under a cron-only pause, the schedule's Run now is not held, so it is
/// queued on its own rather than absorbed. Once resumed, a fire is queued
/// unkeyed again.
#[tokio::test(flavor = "multi_thread")]
async fn a_paused_functions_cron_keeps_one_run_waiting() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (ws, app) = (Uuid::new_v4(), Uuid::new_v4());
    let s = schedule_of(&db, ws, app, "refresh").await;
    sync(&db, &app.to_string(), &[pause("refresh", false, None)])
        .await
        .unwrap();
    let first = queued(fire_as(&db, &s, "scheduled").await);
    assert_eq!(
        fire_as(&db, &s, "scheduled").await,
        Fire::Waiting(first.clone()),
        "the waiting fire absorbs the next"
    );
    assert_eq!(
        runs_of_schedule(&db, &s.id).await,
        1,
        "one run row, not two"
    );

    sync(&db, &app.to_string(), &[pause("refresh", true, None)])
        .await
        .unwrap();
    assert_eq!(
        fire_as(&db, &s, "scheduled").await,
        Fire::Waiting(first.clone()),
        "a cron-only pause holds a cron fire too"
    );
    let manual = queued(fire_as(&db, &s, "manual").await);
    assert_ne!(manual, first, "Run now is not held, so it is not absorbed");
    assert_eq!(runs_of_schedule(&db, &s.id).await, 2);

    sync(&db, &app.to_string(), &[]).await.unwrap();
    let unheld = queued(fire_as(&db, &s, "scheduled").await);
    assert_ne!(unheld, first, "an unheld fire is queued with no key");
    assert_eq!(runs_of_schedule(&db, &s.id).await, 3);
}

/// Every write of the console's map rewrites the app's mirror whole: a
/// pause the map dropped goes, the scope follows the map's, and another
/// app's pause of a function with the same name is not touched.
#[tokio::test(flavor = "multi_thread")]
async fn a_sync_rewrites_one_apps_pauses_whole() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    sync(&db, &b.to_string(), &[pause("refresh", false, None)])
        .await
        .unwrap();
    sync(
        &db,
        &a.to_string(),
        &[pause("refresh", false, None), pause("sync", false, None)],
    )
    .await
    .unwrap();
    sync(&db, &a.to_string(), &[pause("sync", true, Some(600))])
        .await
        .unwrap();
    assert_eq!(
        mirrored(&db, a).await,
        vec![("app_function_schedule".to_string(), format!("{a}/sync"))]
    );
    assert_eq!(
        mirrored(&db, b).await,
        vec![("app_function".to_string(), format!("{b}/refresh"))]
    );
    sync(&db, &a.to_string(), &[]).await.unwrap();
    sync(&db, &b.to_string(), &[]).await.unwrap();
}

pub(crate) async fn runs_of_schedule(db: &DatabaseConnection, schedule_id: &str) -> i64 {
    #[derive(sea_orm::FromQueryResult)]
    struct Row {
        n: i64,
    }
    use sea_orm::FromQueryResult;
    Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT count(*)::bigint AS n FROM agentic_runs WHERE schedule_id = $1",
        [schedule_id.into()],
    ))
    .one(db)
    .await
    .unwrap()
    .expect("a row")
    .n
}
