//! The debts of fences a deleted app left in Airhouse
//! (`agentic_runtime::pipeline_fence_store`; pipelines design §11.12): the
//! delete records one row naming the environments the app's runs and state
//! rows name, none for an app whose pipelines never ran; the debt is not due
//! before the grace period; a claim takes a due debt once; a failure backs
//! off and the last one parks it; and a live app's footprint says whether it
//! ever moved a pipeline's epoch.
//!
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(pipeline_fence_store_test)'

use agentic_runtime::pipeline_fence_store::{
    FENCE_GRACE, Failure, MAX_ATTEMPTS, claim_due, clear, deleted_in_grace, fail, owner_footprint,
    record_owed_in,
};
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement, Value};
use uuid::Uuid;

use crate::queue_support::test_db;

async fn exec(db: &DatabaseConnection, sql: &str, values: Vec<Value>) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .await
    .unwrap();
}

/// A run of `app`'s pipeline: `at` is `(environment, pipeline)`.
async fn run_row(db: &DatabaseConnection, ws: Uuid, app: Uuid, at: (&str, &str), kind: &str) {
    let (env, pipeline) = at;
    exec(
        db,
        "INSERT INTO pipeline_runs \
           (id, workspace_id, app_id, environment, pipeline, kind, trigger, status, epochs_at_start) \
         VALUES ($1, $2, $3, $4, $5, $6, 'manual', 'succeeded', '{}'::jsonb)",
        vec![
            Uuid::new_v4().into(),
            ws.into(),
            app.into(),
            env.into(),
            pipeline.into(),
            kind.into(),
        ],
    )
    .await;
}

/// A state row of `app`'s pipeline: `at` is `(environment, pipeline)`.
async fn state_row(db: &DatabaseConnection, ws: Uuid, app: Uuid, at: (&str, &str), epoch: i64) {
    let (env, pipeline) = at;
    exec(
        db,
        "INSERT INTO airway_workspace_pipeline_state \
           (workspace_id, pipeline_name, state, version, epoch, updated_at) \
         VALUES ($1, $2, '{}'::jsonb, 1, $3, now())",
        vec![
            ws.into(),
            format!("app:{app}/{env}/{pipeline}/issues").into(),
            epoch.into(),
        ],
    )
    .await;
}

/// Make the app's debt due now, as if the grace period had passed.
async fn due_now(db: &DatabaseConnection, app: Uuid) {
    exec(
        db,
        "UPDATE pipeline_fence_debts SET next_attempt_at = now() - interval '1 second' \
          WHERE app_id = $1",
        vec![app.into()],
    )
    .await;
}

async fn debt_field<T: sea_orm::TryGetable>(db: &DatabaseConnection, app: Uuid, expr: &str) -> T {
    db.query_one_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!("SELECT {expr} AS v FROM pipeline_fence_debts WHERE app_id = $1"),
        [app.into()],
    ))
    .await
    .unwrap()
    .unwrap()
    .try_get("", "v")
    .unwrap()
}

#[tokio::test]
async fn the_delete_records_the_environments_and_the_debt_waits_out_the_grace() {
    let Some(db) = test_db().await else {
        return;
    };
    let ws = Uuid::new_v4();
    let app = Uuid::new_v4();
    run_row(&db, ws, app, ("production", "github"), "incremental").await;
    state_row(&db, ws, app, ("staging", "github"), 0).await;
    state_row(&db, ws, app, ("production", "slack"), 0).await;

    assert!(record_owed_in(&db, ws, app, "acme").await.unwrap());
    assert!(
        !record_owed_in(&db, ws, app, "acme").await.unwrap(),
        "a second record of the same app writes nothing"
    );
    let envs: serde_json::Value = debt_field(&db, app, "environments").await;
    assert_eq!(envs, serde_json::json!(["production", "staging"]));
    let slug: String = debt_field(&db, app, "app_slug").await;
    assert_eq!(slug, "acme");
    let grace: f64 = debt_field(
        &db,
        app,
        "EXTRACT(EPOCH FROM next_attempt_at - deleted_at)::float8",
    )
    .await;
    assert_eq!(grace as u64, FENCE_GRACE.as_secs());

    let claimed = claim_due(&db, 1000).await.unwrap();
    assert!(
        claimed.iter().all(|d| d.app_id != app),
        "not due inside the grace period"
    );
}

#[tokio::test]
async fn an_app_whose_pipelines_never_ran_owes_nothing() {
    let Some(db) = test_db().await else {
        return;
    };
    let ws = Uuid::new_v4();
    let app = Uuid::new_v4();
    let other = Uuid::new_v4();
    run_row(&db, ws, other, ("production", "github"), "incremental").await;
    assert!(!record_owed_in(&db, ws, app, "plain").await.unwrap());
}

#[tokio::test]
async fn a_due_debt_is_claimed_once_and_closed() {
    let Some(db) = test_db().await else {
        return;
    };
    let ws = Uuid::new_v4();
    let app = Uuid::new_v4();
    run_row(&db, ws, app, ("production", "github"), "incremental").await;
    record_owed_in(&db, ws, app, "acme").await.unwrap();
    due_now(&db, app).await;

    let first = claim_due(&db, 1000).await.unwrap();
    let mine: Vec<_> = first.iter().filter(|d| d.app_id == app).collect();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].workspace_id, ws);
    assert_eq!(mine[0].environments, vec!["production".to_string()]);
    let again = claim_due(&db, 1000).await.unwrap();
    assert!(
        again.iter().all(|d| d.app_id != app),
        "a claim moves the debt out"
    );

    clear(&db, app).await.unwrap();
    due_now(&db, app).await;
    let after = claim_due(&db, 1000).await.unwrap();
    assert!(
        after.iter().all(|d| d.app_id != app),
        "a closed debt is never claimed"
    );
    assert_eq!(fail(&db, app, "late").await.unwrap(), Failure::Settled);
}

#[tokio::test]
async fn failures_back_off_and_the_last_parks_the_debt() {
    let Some(db) = test_db().await else {
        return;
    };
    let ws = Uuid::new_v4();
    let app = Uuid::new_v4();
    run_row(&db, ws, app, ("production", "github"), "incremental").await;
    record_owed_in(&db, ws, app, "acme").await.unwrap();

    assert_eq!(
        fail(&db, app, &"x".repeat(1000)).await.unwrap(),
        Failure::Retry { attempts: 1 }
    );
    let wait: f64 = debt_field(
        &db,
        app,
        "EXTRACT(EPOCH FROM next_attempt_at - now())::float8",
    )
    .await;
    assert!(
        (500.0..=601.0).contains(&wait),
        "10 minutes after one failure: {wait}"
    );
    let error: String = debt_field(&db, app, "last_error").await;
    assert_eq!(error.chars().count(), 300);

    exec(
        &db,
        "UPDATE pipeline_fence_debts SET attempts = $2 WHERE app_id = $1",
        vec![app.into(), (MAX_ATTEMPTS - 1).into()],
    )
    .await;
    assert_eq!(
        fail(&db, app, "still down").await.unwrap(),
        Failure::Abandoned {
            attempts: MAX_ATTEMPTS
        }
    );
    due_now(&db, app).await;
    let claimed = claim_due(&db, 1000).await.unwrap();
    assert!(
        claimed.iter().all(|d| d.app_id != app),
        "a parked debt is never claimed"
    );
}

#[tokio::test]
async fn a_live_apps_footprint_says_whether_it_moved_the_epoch() {
    let Some(db) = test_db().await else {
        return;
    };
    let ws = Uuid::new_v4();
    let fresh = Uuid::new_v4();
    run_row(&db, ws, fresh, ("production", "github"), "incremental").await;
    state_row(&db, ws, fresh, ("production", "github"), 0).await;
    let f = owner_footprint(&db, ws, fresh, "github").await.unwrap();
    assert!(!f.controls);
    assert_eq!(f.max_epoch, 0);

    let reset = Uuid::new_v4();
    run_row(&db, ws, reset, ("staging", "github"), "reset").await;
    let f = owner_footprint(&db, ws, reset, "github").await.unwrap();
    assert!(f.controls, "a reset in any environment counts");
    assert!(
        !owner_footprint(&db, ws, reset, "slack")
            .await
            .unwrap()
            .controls,
        "only the named pipeline's runs count"
    );

    let moved = Uuid::new_v4();
    state_row(&db, ws, moved, ("production", "github"), 3).await;
    state_row(&db, ws, moved, ("production", "slack"), 7).await;
    let f = owner_footprint(&db, ws, moved, "github").await.unwrap();
    assert_eq!(f.max_epoch, 3, "only the named pipeline's state rows count");

    let none = owner_footprint(&db, ws, Uuid::new_v4(), "github")
        .await
        .unwrap();
    assert!(!none.controls);
    assert_eq!(none.max_epoch, 0);
}

#[tokio::test]
async fn other_deleted_apps_count_only_inside_their_grace() {
    let Some(db) = test_db().await else {
        return;
    };
    let ws = Uuid::new_v4();
    let (this, recent, old) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    for (app, slug) in [(this, "acme"), (recent, "acme"), (old, "acme")] {
        run_row(&db, ws, app, ("production", "github"), "incremental").await;
        record_owed_in(&db, ws, app, slug).await.unwrap();
    }
    exec(
        &db,
        "UPDATE pipeline_fence_debts SET deleted_at = now() - interval '25 hours' \
          WHERE app_id = $1",
        vec![old.into()],
    )
    .await;
    let others = deleted_in_grace(&db, ws, this).await.unwrap();
    assert_eq!(others, vec![(recent, "acme".to_string())]);
}
