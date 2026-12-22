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
//! (`function_schedule::fire`). A run with no scope is held by no app. The
//! same stamp writes the run's function (`app_function_name`), which an
//! operator's function pause matches (`crate::function_hold`).

//!
//! **Writing a hold** ([`hold`], [`release`], [`held`]) is the app's own
//! (`ctx.tasks.hold`, `host/tasks_hold_op.rs`). The row keeps ids and
//! who/when: the target, who held it (`fn:<function>` and the invocation),
//! when, until when, and a short label the app gave (`reason`, bounded like
//! a task's `ref`). It never carries the app's data.

use chrono::{DateTime, FixedOffset};
use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, FromQueryResult, Statement};

/// The environment a run names when it names none.
pub const PRODUCTION: &str = "production";

/// An app environment, as a hold's target and a run's `app_scope`:
/// `<app_id>/<environment>`, `production` when `environment` is `None`. App
/// ids are uuids and environment names never contain `/`
/// (`function_schedule`'s module docs), so the two parts never run together.
pub fn app_scope(app_id: &str, environment: Option<&str>) -> String {
    format!("{app_id}/{}", environment.unwrap_or(PRODUCTION))
}

/// Write root run `run_id`'s `app_scope` and `app_function_name` (the
/// function it runs, which an operator's function pause matches,
/// `crate::function_hold`), on the connection (or transaction) that inserted
/// it.
pub async fn stamp_app_scope(
    db: &impl ConnectionTrait,
    run_id: &str,
    scope: &str,
    function_name: &str,
) -> Result<(), DbErr> {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_runs SET app_scope = $2, app_function_name = $3 WHERE id = $1",
        [run_id.into(), scope.into(), function_name.into()],
    ))
    .await?;
    Ok(())
}

/// An app environment's hold in force.
#[derive(Debug, Clone, PartialEq, Eq, FromQueryResult)]
pub struct AppHold {
    pub reason: String,
    pub held_by: String,
    /// When the hold began. A hold renewed while in force keeps its start.
    pub since: DateTime<FixedOffset>,
    /// When it lifts by itself; `None` holds until released.
    pub until: Option<DateTime<FixedOffset>>,
}

/// The unexpired-pause test, over `agentic_queue_pauses` alias `p`: the one
/// `oxy_airconductor::crud::run_is_paused_sql` applies, so what [`held`]
/// answers is what the selections hold.
const LIVE: &str = "(p.expires_at IS NULL OR p.expires_at > now())";

/// Hold `scope` (an [`app_scope`]): no queued root run of it starts until
/// [`release`], or until `for_secs` pass. A hold already in force is renewed
/// in place: its reason, holder and end are replaced and its start kept. A
/// lapsed hold's row is reused as a new hold. Answers the hold now in force.
pub async fn hold(
    db: &impl ConnectionTrait,
    scope: &str,
    reason: &str,
    held_by: &str,
    for_secs: Option<i64>,
) -> Result<AppHold, DbErr> {
    let sql = format!(
        "INSERT INTO agentic_queue_pauses AS p \
             (id, scope, target, reason, paused_by, paused_at, expires_at) \
         VALUES ($1, 'app', $2, $3, $4, now(), \
                 CASE WHEN $5::bigint IS NULL THEN NULL \
                      ELSE now() + make_interval(secs => $5::bigint) END) \
         ON CONFLICT (scope, target) DO UPDATE SET \
             reason = EXCLUDED.reason, \
             paused_by = EXCLUDED.paused_by, \
             paused_at = CASE WHEN {LIVE} THEN p.paused_at ELSE EXCLUDED.paused_at END, \
             expires_at = EXCLUDED.expires_at \
         RETURNING p.reason, p.paused_by AS held_by, p.paused_at AS since, \
                   p.expires_at AS until"
    );
    AppHold::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        [
            uuid::Uuid::new_v4().into(),
            scope.into(),
            reason.into(),
            held_by.into(),
            for_secs.into(),
        ],
    ))
    .one(db)
    .await?
    .ok_or_else(|| DbErr::RecordNotFound("the hold was written but not returned".into()))
}

/// Lift `scope`'s hold. Whether one was in force; a lapsed row is removed
/// too and answers `false`.
pub async fn release(db: &impl ConnectionTrait, scope: &str) -> Result<bool, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        live: bool,
    }
    let rows = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!(
            "DELETE FROM agentic_queue_pauses p WHERE p.scope = 'app' AND p.target = $1 \
             RETURNING {LIVE} AS live"
        ),
        [scope.into()],
    ))
    .all(db)
    .await?;
    Ok(rows.iter().any(|r| r.live))
}

/// `scope`'s hold in force, if any.
pub async fn held(db: &impl ConnectionTrait, scope: &str) -> Result<Option<AppHold>, DbErr> {
    AppHold::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!(
            "SELECT p.reason, p.paused_by AS held_by, p.paused_at AS since, \
                    p.expires_at AS until \
             FROM agentic_queue_pauses p \
             WHERE p.scope = 'app' AND p.target = $1 AND {LIVE}"
        ),
        [scope.into()],
    ))
    .one(db)
    .await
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
