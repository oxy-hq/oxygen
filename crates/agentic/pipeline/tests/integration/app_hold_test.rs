//! An app environment's hold of its own queued work (pause scope `app`,
//! `internal-docs/2026-12-21-app-task-groups-design.md` §3.2): its runs are
//! queued through the real seeds, the latency worker passes over the held
//! ones without claiming them, and once the hold lifts it starts them.
//!
//! Run:
//!   cargo nextest run -p agentic-pipeline --test integration -E 'test(app_hold_test)'

use agentic_runtime::app_function_queue::{AppFunctionJob, enqueue_app_function_job_in};
use agentic_runtime::app_hold::app_scope;
use oxy_airconductor::crud as queue_crud;
use oxy_airconductor::task_queue::DurableTaskQueue;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use uuid::Uuid;

use crate::automation_recovery_test::test_db;
use crate::function_retries_test::{Flaky, latency_pass_with_state, settle};
use crate::scheduler_test::FakeWorkspace;

/// Queue one run of `app`'s `refresh` as Run now does, in `environment`
/// (`None` is production).
async fn queue_run(
    db: &DatabaseConnection,
    ws: Uuid,
    app: Uuid,
    environment: Option<&str>,
) -> String {
    let app = app.to_string();
    enqueue_app_function_job_in(
        db,
        &DurableTaskQueue,
        AppFunctionJob {
            app_id: &app,
            function_name: "refresh",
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

/// Fire a production cron of `app`'s `refresh` through the scheduler.
async fn fire_cron(db: &DatabaseConnection, ws: Uuid, app: Uuid) -> String {
    use agentic_pipeline::scheduler::{ScheduleInput, create_schedule, run_schedule_now};
    let s = create_schedule(
        db,
        ws,
        ScheduleInput {
            name: format!("fn:{app}/refresh"),
            target_kind: "function".into(),
            target_ref: format!("{app}/refresh"),
            question: None,
            variables: None,
            cron_expr: "*/5 * * * *".into(),
            timezone: "UTC".into(),
            enabled: true,
        },
    )
    .await
    .expect("create schedule");
    run_schedule_now(db, ws, &FakeWorkspace, &s.id)
        .await
        .expect("fire the schedule")
}

/// A hold as the app writes it.
async fn hold(db: &DatabaseConnection, scope: &str) -> Uuid {
    let id = Uuid::new_v4();
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO agentic_queue_pauses (id, scope, target, reason, paused_by) \
         VALUES ($1, 'app', $2, 'test', 'app')",
        [id.into(), scope.into()],
    ))
    .await
    .unwrap();
    id
}

async fn release(db: &DatabaseConnection, id: Uuid) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "DELETE FROM agentic_queue_pauses WHERE id = $1",
        [id.into()],
    ))
    .await
    .unwrap();
}

async fn pending(db: &DatabaseConnection, ws: Uuid) -> Vec<String> {
    let mut ids: Vec<String> = queue_crud::find_pending_global_runs(db, Some(ws))
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.run_id)
        .collect();
    ids.sort();
    ids
}

fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids
}

/// Both writers of an app function's root run stamp its app environment.
#[tokio::test(flavor = "multi_thread")]
async fn every_app_function_run_carries_its_app_environment() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (ws, app) = (Uuid::new_v4(), Uuid::new_v4());
    let prod = queue_run(&db, ws, app, None).await;
    let dev = queue_run(&db, ws, app, Some("dev-tay")).await;
    let cron = fire_cron(&db, ws, app).await;

    #[derive(sea_orm::FromQueryResult)]
    struct Row {
        app_scope: Option<String>,
    }
    for (run, want) in [
        (&prod, app_scope(&app.to_string(), None)),
        (&dev, app_scope(&app.to_string(), Some("dev-tay"))),
        (&cron, app_scope(&app.to_string(), None)),
    ] {
        use sea_orm::FromQueryResult;
        let row = Row::find_by_statement(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT app_scope FROM agentic_runs WHERE id = $1",
            [run.clone().into()],
        ))
        .one(&db)
        .await
        .unwrap()
        .expect("run");
        assert_eq!(row.app_scope.as_deref(), Some(want.as_str()), "{run}");
    }
}

/// A hold of app A's production holds its Run now and its cron fire, and
/// nothing else: not A's other environment, not app B in the same workspace.
/// The held runs are never claimed, so they spend no claim and no attempt;
/// releasing the hold starts them on the next pass.
#[tokio::test(flavor = "multi_thread")]
async fn a_held_app_environment_starts_nothing_until_it_is_released() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let ws = Uuid::new_v4();
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    let a_prod = queue_run(&db, ws, a, None).await;
    let a_cron = fire_cron(&db, ws, a).await;
    let a_dev = queue_run(&db, ws, a, Some("dev-tay")).await;
    let b_prod = queue_run(&db, ws, b, None).await;

    let id = hold(&db, &app_scope(&a.to_string(), None)).await;
    assert_eq!(
        pending(&db, ws).await,
        sorted(vec![a_dev.clone(), b_prod.clone()]),
        "the hold takes A's production runs out of the selection, and only them"
    );

    let function = Flaky::new(0);
    let state = std::sync::Arc::new(agentic_runtime::state::RuntimeState::telling_nobody());
    latency_pass_with_state(&db, ws, &function, state.clone()).await;
    for run in [&a_dev, &b_prod] {
        let ended = settle(&db, run).await;
        assert_eq!(ended.task_status.as_deref(), Some("done"), "{run}");
        assert_eq!(function.starts(run), 1, "{run}");
    }
    for run in [&a_prod, &a_cron] {
        assert_eq!(function.starts(run), 0, "held: {run}");
        let row = queue_crud::get_queue_entry(&db, run)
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

    release(&db, id).await;
    assert_eq!(
        pending(&db, ws).await,
        sorted(vec![a_prod.clone(), a_cron.clone()])
    );
    latency_pass_with_state(&db, ws, &function, state).await;
    for run in [&a_prod, &a_cron] {
        let ended = settle(&db, run).await;
        assert_eq!(ended.task_status.as_deref(), Some("done"), "{run}");
        assert_eq!(function.starts(run), 1, "{run}");
    }
}

/// A hold whose `expires_at` has passed holds nothing, as a staff pause.
#[tokio::test(flavor = "multi_thread")]
async fn an_expired_hold_holds_nothing() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (ws, app) = (Uuid::new_v4(), Uuid::new_v4());
    let run = queue_run(&db, ws, app, None).await;
    let id = hold(&db, &app_scope(&app.to_string(), None)).await;
    assert!(pending(&db, ws).await.is_empty());
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_queue_pauses SET expires_at = now() - interval '1 second' WHERE id = $1",
        [id.into()],
    ))
    .await
    .unwrap();
    assert_eq!(pending(&db, ws).await, vec![run]);
    release(&db, id).await;
}

/// A cron of a held app environment leaves one run waiting, not one per
/// fire: the second fire joins the first (`run_schedule_now` answers the
/// waiting run, and no second run row is written). Once released, a fire is
/// queued unkeyed again.
#[tokio::test(flavor = "multi_thread")]
async fn a_held_cron_keeps_one_run_waiting() {
    use agentic_pipeline::scheduler::{ScheduleInput, create_schedule, run_schedule_now};
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (ws, app) = (Uuid::new_v4(), Uuid::new_v4());
    let scope = app_scope(&app.to_string(), None);
    agentic_runtime::app_hold::hold(&db, &scope, "budget", "fn:guard/1", None)
        .await
        .unwrap();
    let s = create_schedule(
        &db,
        ws,
        ScheduleInput {
            name: format!("fn:{app}/refresh"),
            target_kind: "function".into(),
            target_ref: format!("{app}/refresh"),
            question: None,
            variables: None,
            cron_expr: "*/5 * * * *".into(),
            timezone: "UTC".into(),
            enabled: true,
        },
    )
    .await
    .expect("create schedule");
    let first = run_schedule_now(&db, ws, &FakeWorkspace, &s.id)
        .await
        .unwrap();
    let second = run_schedule_now(&db, ws, &FakeWorkspace, &s.id)
        .await
        .unwrap();
    assert_eq!(second, first, "the waiting fire absorbs the next");
    assert_eq!(
        runs_of_schedule(&db, &s.id).await,
        1,
        "one run row, not two"
    );

    assert!(
        agentic_runtime::app_hold::release(&db, &scope)
            .await
            .unwrap()
    );
    let third = run_schedule_now(&db, ws, &FakeWorkspace, &s.id)
        .await
        .unwrap();
    assert_ne!(third, first, "an unheld fire is queued with no key");
    assert_eq!(runs_of_schedule(&db, &s.id).await, 2);
}

async fn runs_of_schedule(db: &DatabaseConnection, schedule_id: &str) -> i64 {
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

/// What `ctx.tasks.hold` writes and `held` reads (`agentic_runtime::app_hold`):
/// a renewal keeps its start and replaces reason, holder and end; a lapsed
/// hold reads as none, `release` of it answers `false`, and a new hold after
/// it starts afresh.
#[tokio::test(flavor = "multi_thread")]
async fn a_hold_renews_in_place_and_a_lapsed_one_reads_as_none() {
    use agentic_runtime::app_hold::{held, hold, release};
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let scope = app_scope(&Uuid::new_v4().to_string(), Some("dev-tay"));
    assert_eq!(held(&db, &scope).await.unwrap(), None);

    let first = hold(&db, &scope, "budget", "fn:guard/1", Some(3600))
        .await
        .unwrap();
    assert!(first.until.is_some());
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let renewed = hold(&db, &scope, "still over", "fn:guard/2", None)
        .await
        .unwrap();
    assert_eq!(renewed.since, first.since, "a renewal keeps its start");
    assert_eq!(renewed.reason, "still over");
    assert_eq!(renewed.held_by, "fn:guard/2");
    assert_eq!(renewed.until, None);
    assert_eq!(held(&db, &scope).await.unwrap(), Some(renewed.clone()));

    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_queue_pauses SET expires_at = now() - interval '1 second' \
         WHERE scope = 'app' AND target = $1",
        [scope.clone().into()],
    ))
    .await
    .unwrap();
    assert_eq!(held(&db, &scope).await.unwrap(), None, "lapsed");
    let fresh = hold(&db, &scope, "", "fn:guard/3", None).await.unwrap();
    assert!(
        fresh.since > renewed.since,
        "a lapsed hold's row starts afresh"
    );

    assert!(release(&db, &scope).await.unwrap());
    hold(&db, &scope, "", "fn:guard/4", Some(60)).await.unwrap();
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_queue_pauses SET expires_at = now() - interval '1 second' \
         WHERE scope = 'app' AND target = $1",
        [scope.clone().into()],
    ))
    .await
    .unwrap();
    assert!(
        !release(&db, &scope).await.unwrap(),
        "nothing was in force to release"
    );
}
