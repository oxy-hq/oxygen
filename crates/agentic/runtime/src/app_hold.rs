//! An app environment's hold of its own queued work
//! (`internal-docs/2026-12-21-app-task-groups-design.md` §3.2).
//!
//! A hold is a row of `agentic_queue_pauses` with scope `app` and target the
//! app environment's [`app_scope`]; the run selections hold every root run
//! whose `agentic_runs.app_scope` it names
//! (`oxy_airconductor::crud::run_is_paused_sql`). So every root run of an app
//! function carries its scope, stamped where it is inserted
//! ([`stamp_app_scope`]): the seed behind Run now, an environment's run, a
//! webhook, an event delivery and `ctx.tasks`
//! (`app_function_queue::seed_app_function_task_keyed`), and the cron fire
//! (`function_schedule::fire`). A run with no scope is held by no app.

use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, Statement};

/// The environment a run names when it names none.
pub const PRODUCTION: &str = "production";

/// An app environment, as a hold's target and a run's `app_scope`:
/// `<app_id>/<environment>`, `production` when `environment` is `None`. App
/// ids are uuids and environment names never contain `/`
/// (`function_schedule`'s module docs), so the two parts never run together.
pub fn app_scope(app_id: &str, environment: Option<&str>) -> String {
    format!("{app_id}/{}", environment.unwrap_or(PRODUCTION))
}

/// Write root run `run_id`'s `app_scope`, on the connection (or
/// transaction) that inserted it.
pub async fn stamp_app_scope(
    db: &impl ConnectionTrait,
    run_id: &str,
    scope: &str,
) -> Result<(), DbErr> {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_runs SET app_scope = $2 WHERE id = $1",
        [run_id.into(), scope.into()],
    ))
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_is_named_when_the_run_names_no_environment() {
        assert_eq!(app_scope("a1", None), "a1/production");
        assert_eq!(app_scope("a1", Some("dev-tay")), "a1/dev-tay");
    }
}
