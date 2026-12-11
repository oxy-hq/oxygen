//! Run-row fixtures the queue's tests share, from `agentic-runtime`'s
//! `stuck_run_sweeper_test` (which stays there) when these tests moved with
//! the queue (AC1).

use sea_orm::DatabaseConnection;

/// Push a run's `updated_at` back by `secs`, past a sweep's grace.
pub(crate) async fn age_run(db: &DatabaseConnection, run_id: &str, secs: i64) {
    use sea_orm::{ConnectionTrait, Statement};
    db.execute_raw(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE agentic_runs SET updated_at = updated_at - ($1 || ' seconds')::interval WHERE id = $2",
        [secs.into(), run_id.into()],
    ))
    .await
    .unwrap();
}

/// A root run of `source_type` with no queue row.
pub(crate) async fn seed_run(db: &DatabaseConnection, source_type: &str) -> String {
    let run_id = format!("{source_type}-stuck-{}", uuid::Uuid::new_v4());
    agentic_runtime::crud::insert_run(db, &run_id, "Q", None, source_type, None, uuid::Uuid::nil())
        .await
        .unwrap();
    run_id
}
