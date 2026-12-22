//! Both writers of an `app_function` root store its scope and its group
//! (`internal-docs/2026-12-21-app-task-groups-design.md` §3.2): the seed
//! every host path queues through, and the cron fire, which reads the group
//! from its schedule row's `variables`. `oxy-guards`'
//! `app_function_roots_carry_their_scope` holds that these are the only two.
//!
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(app_run_scope_test)'

use agentic_core::concurrency_group::GroupSpec;
use agentic_runtime::app_function_queue::{AppFunctionSeed, enqueue_app_function_task};
use agentic_runtime::app_function_task::AppFunctionTask;
use agentic_runtime::entity::schedule;
use agentic_runtime::function_schedule::Fire;
use oxy_airconductor::task_queue::DurableTaskQueue;
use sea_orm::{
    ActiveModelTrait, ConnectionTrait, DatabaseConnection, IntoActiveModel, TransactionTrait,
};

use crate::queue_support::test_db;

/// `(app_scope, concurrency_key, concurrency_max)` of a run.
type Scope = (Option<String>, Option<String>, Option<i32>);

async fn scope_of(db: &DatabaseConnection, run_id: &str) -> Scope {
    let row = db
        .query_one_raw(sea_orm::Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT app_scope, concurrency_key, concurrency_max FROM agentic_runs WHERE id = $1",
            [run_id.into()],
        ))
        .await
        .unwrap()
        .expect("the run");
    (
        row.try_get("", "app_scope").unwrap(),
        row.try_get("", "concurrency_key").unwrap(),
        row.try_get("", "concurrency_max").unwrap(),
    )
}

fn model(max: u32) -> GroupSpec {
    GroupSpec {
        group: "model".to_string(),
        max,
    }
}

async fn seed(
    db: &DatabaseConnection,
    app: &str,
    environment: Option<&str>,
    concurrency: Option<GroupSpec>,
) -> String {
    let mut task = AppFunctionTask::new(app.to_string(), "call-model");
    task.trigger = Some("task".into());
    task.environment = environment.map(str::to_string);
    let seed = AppFunctionSeed {
        workspace_id: uuid::Uuid::new_v4(),
        policy: None,
        task,
        concurrency,
    };
    let txn = db.begin().await.unwrap();
    let run_id = enqueue_app_function_task(&txn, &DurableTaskQueue, seed)
        .await
        .expect("seed");
    txn.commit().await.unwrap();
    run_id
}

#[tokio::test(flavor = "multi_thread")]
async fn a_seeded_run_carries_its_app_environment_and_its_group() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let app = uuid::Uuid::new_v4().to_string();

    let grouped = seed(&db, &app, None, Some(model(3))).await;
    assert_eq!(
        scope_of(&db, &grouped).await,
        (
            Some(format!("{app}/production")),
            Some(format!("{app}/production/model")),
            Some(3)
        )
    );

    let sandbox = seed(&db, &app, Some("dev-ana"), Some(model(3))).await;
    assert_eq!(
        scope_of(&db, &sandbox).await,
        (
            Some(format!("{app}/dev-ana")),
            Some(format!("{app}/dev-ana/model")),
            Some(3)
        ),
        "a sandbox's group is its own"
    );

    let plain = seed(&db, &app, None, None).await;
    assert_eq!(
        scope_of(&db, &plain).await,
        (Some(format!("{app}/production")), None, None),
        "a run in no group still carries its app"
    );
}

async fn schedule_row(
    db: &DatabaseConnection,
    target_ref: String,
    variables: Option<serde_json::Value>,
) -> schedule::Model {
    let now = chrono::Utc::now().fixed_offset();
    schedule::Model {
        id: uuid::Uuid::new_v4().to_string(),
        workspace_id: uuid::Uuid::new_v4(),
        project_id: None,
        branch_id: None,
        name: format!("fn:{target_ref}"),
        target_kind: "function".to_string(),
        target_ref,
        question: None,
        variables,
        cron_expr: "0 * * * *".to_string(),
        timezone: "UTC".to_string(),
        enabled: true,
        next_run_at: now,
        last_fired_at: None,
        last_run_id: None,
        last_error: None,
        missed_runs: 0,
        last_missed_at: None,
        created_at: now,
        updated_at: now,
    }
    .into_active_model()
    .insert(db)
    .await
    .expect("insert schedule")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cron_fire_carries_the_group_its_row_was_stamped_with() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let app = uuid::Uuid::new_v4().to_string();
    let fire = |s: schedule::Model| {
        let db = db.clone();
        async move {
            let fired =
                agentic_runtime::function_schedule::fire(&db, &DurableTaskQueue, &s, "scheduled")
                    .await
                    .expect("fire");
            // Nothing holds the app here, so every fire queues a run of its own.
            match fired {
                Fire::Queued(run_id) => run_id,
                Fire::Waiting(run_id) => panic!("fire joined waiting run {run_id}"),
            }
        }
    };

    let stamped = serde_json::json!({ "concurrency": { "group": "model", "max": 2 } });
    let row = schedule_row(&db, format!("{app}/staging/sweep"), Some(stamped)).await;
    let run = fire(row).await;
    assert_eq!(
        scope_of(&db, &run).await,
        (
            Some(format!("{app}/staging")),
            Some(format!("{app}/staging/model")),
            Some(2)
        )
    );

    // A row stamped before groups existed, or with a block publish refuses,
    // fires in no group: the run still carries its app.
    for variables in [
        None,
        Some(serde_json::json!({ "task_policy": null })),
        Some(serde_json::json!({ "concurrency": { "group": "model", "max": 40 } })),
    ] {
        let row = schedule_row(&db, format!("{app}/sweep"), variables.clone()).await;
        let run = fire(row).await;
        assert_eq!(
            scope_of(&db, &run).await,
            (Some(format!("{app}/production")), None, None),
            "{variables:?}"
        );
    }
}

/// The run's function, which an operator's function pause matches
/// (`agentic_runtime::function_hold`).
async fn function_of(db: &DatabaseConnection, run_id: &str) -> Option<String> {
    db.query_one_raw(sea_orm::Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT app_function_name FROM agentic_runs WHERE id = $1",
        [run_id.into()],
    ))
    .await
    .unwrap()
    .expect("the run")
    .try_get("", "app_function_name")
    .unwrap()
}

/// Both writers store the function the run runs: the seed's from its task,
/// the cron fire's from its schedule's target (its `name` is the schedule's,
/// so the function is in no other column).
#[tokio::test(flavor = "multi_thread")]
async fn both_writers_carry_the_function_the_run_runs() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let app = uuid::Uuid::new_v4().to_string();
    let seeded = seed(&db, &app, Some("dev-ana"), None).await;
    assert_eq!(
        function_of(&db, &seeded).await.as_deref(),
        Some("call-model")
    );

    let row = schedule_row(&db, format!("{app}/staging/sweep"), None).await;
    let fired = agentic_runtime::function_schedule::fire(&db, &DurableTaskQueue, &row, "scheduled")
        .await
        .expect("fire");
    let Fire::Queued(run) = fired else {
        panic!("nothing holds the app: {fired:?}");
    };
    assert_eq!(function_of(&db, &run).await.as_deref(), Some("sweep"));
}
