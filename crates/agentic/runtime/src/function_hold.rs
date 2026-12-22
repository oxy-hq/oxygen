//! An operator's pause of one app function, as the queue holds it
//! (`internal-docs/2026-12-21-app-task-groups-design.md` §3.2, "The staff
//! function pause", PR 2c).
//!
//! The pause is set on the app: `apps.function_pauses`, written by the
//! custom-app console's functions access (`PUT …/functions-access/{function}`)
//! and read at admission, where a route call or a webhook is refused at once.
//! That map stays the record. What holds a queued run is a row of
//! `agentic_queue_pauses` that the same write mirrors, in the same
//! transaction, through [`sync`]:
//!
//! - scope `app_function` for a pause of every way the function starts, and
//!   `app_function_schedule` for a pause of its cron fires only (the map's
//!   scope `schedule`);
//! - target `<app_id>/<function>` ([`target`]): every environment of the app,
//!   as admission holds it, since the map is one per app;
//! - the pause's reason, who set it and when, and its `until` as
//!   `expires_at`, so it lifts by itself at the same instant admission stops
//!   refusing.
//!
//! The run selections then pass over the function's queued runs
//! (`oxy_airconductor::crud::run_is_paused_sql`, which matches a run through
//! its `app_scope` and `app_function_name`, `crate::app_hold::stamp_app_scope`):
//! nothing is claimed, so nothing is refused, failed or retried, and lifting
//! the pause starts them on the next pass.
//!
//! **[`sync`] rewrites an app's rows whole**: every write of the map passes
//! every pause in force, so a row the map no longer holds (resumed, or run
//! out) goes with the write that dropped it. The app row's lock, which the
//! console's write takes, orders two writers of one app.
//!
//! **A write that skips the mirror is reconciled.** A build before this one
//! writes the map and not the mirror: during a rolling deploy, or after a
//! revert and a roll forward, a resume it serves would leave the function
//! held with nothing in the console to say so, and a pause it sets would not
//! hold. So every serve process compares each app's map with its rows once a
//! minute and rewrites the ones that differ (`oxy-api-custom-apps`'
//! `function_hold_reconcile`, over [`mirrored`], [`mirrored_apps`] and
//! [`same_holds`]).
//!
//! **The app's own switch rides on the same rows.** `apps.functions_paused`
//! (with its note, the map's `"*"` key) is passed to [`sync`] as a pause of
//! function [`APP_KEY`], and stored as scope [`APP_SCOPE`], target
//! `<app_id>`: every run of the app, every environment and every trigger. So
//! it is written, read back and reconciled with the function pauses, by the
//! same calls.
//!
//! **The org's kill switch** (`pause_app_functions`) has no write of its own
//! to ride on: it is a feature flag. The reconcile evaluates it for every app
//! and keeps one row per app of a stopped org, scope [`ORG_SCOPE`], target
//! `<app_id>` ([`org_mirrored`], [`org_hold`], [`org_release`]).
//!
//! **Lifting with a discard.** An operator lifting an app's or an org's pause
//! may drop the runs it held instead of starting them, in the transaction that
//! lifts it, before the row goes: the queue chooses them and cancels their
//! rows (`oxy_airconductor::crud::cancel_held_runs`), and [`end_discarded`]
//! ends each run.

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, FromQueryResult, Statement};

/// The scope of a pause of every way a function starts
/// (`oxy_airconductor::crud::APP_FUNCTION_SCOPE`).
pub const SCOPE: &str = "app_function";

/// The scope of a pause of a function's cron fires only
/// (`oxy_airconductor::crud::APP_FUNCTION_SCHEDULE_SCOPE`).
pub const SCHEDULE_SCOPE: &str = "app_function_schedule";

/// The scope of the app's own switch as the queue holds it
/// (`oxy_airconductor::crud::APP_FUNCTIONS_PAUSED_SCOPE`). Target `<app_id>`.
pub const APP_SCOPE: &str = "app_functions_paused";

/// The scope of the org's kill switch as it holds one app of the org
/// (`oxy_airconductor::crud::ORG_FUNCTIONS_PAUSED_SCOPE`). Target `<app_id>`.
pub const ORG_SCOPE: &str = "org_functions_paused";

/// The function name that stands for the app's own switch in [`sync`] and
/// [`mirrored`]: the key of its note in `apps.function_pauses`. No function is
/// named `*`.
pub const APP_KEY: &str = "*";

/// The trigger label of a cron fire (`function_schedule::fire`); a run with
/// no trigger label is read as one too, as admission reads it.
pub const CRON_TRIGGER: &str = "scheduled";

/// One function pause in force, as the console stored it; the app's own
/// switch when `function` is [`APP_KEY`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionPause {
    pub function: String,
    /// The map's scope `schedule`: only cron fires are held.
    pub cron_only: bool,
    pub reason: String,
    pub paused_by: String,
    pub paused_at: DateTime<Utc>,
    pub until: Option<DateTime<Utc>>,
}

/// The target of `function`'s pause in app `app_id`: `<app_id>/<function>`.
/// App ids are uuids and function names never contain `/`.
pub fn target(app_id: &str, function: &str) -> String {
    format!("{app_id}/{function}")
}

/// The rows of app `app_id`'s own pauses, function and app-level, over
/// `agentic_queue_pauses` alias-free: what [`sync`] replaces and [`mirrored`]
/// reads. `$1` is the app id. The org's rows are not the app's.
fn own_rows_sql() -> String {
    format!(
        "((scope IN ('{SCOPE}', '{SCHEDULE_SCOPE}') AND split_part(target, '/', 1) = $1) \
          OR (scope = '{APP_SCOPE}' AND target = $1))"
    )
}

/// Replace app `app_id`'s mirrored function pauses, and its own switch (a
/// pause of [`APP_KEY`]), with `pauses`, on the transaction that wrote
/// `apps.function_pauses` (see the module docs).
pub async fn sync(
    db: &impl ConnectionTrait,
    app_id: &str,
    pauses: &[FunctionPause],
) -> Result<(), DbErr> {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!("DELETE FROM agentic_queue_pauses WHERE {}", own_rows_sql()),
        [app_id.into()],
    ))
    .await?;
    for pause in pauses {
        let (scope, target) = if pause.function == APP_KEY {
            (APP_SCOPE, app_id.to_string())
        } else if pause.cron_only {
            (SCHEDULE_SCOPE, target(app_id, &pause.function))
        } else {
            (SCOPE, target(app_id, &pause.function))
        };
        db.execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "INSERT INTO agentic_queue_pauses \
                 (id, scope, target, reason, paused_by, paused_at, expires_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
            [
                uuid::Uuid::new_v4().into(),
                scope.into(),
                target.into(),
                pause.reason.clone().into(),
                pause.paused_by.clone().into(),
                pause.paused_at.into(),
                pause.until.into(),
            ],
        ))
        .await?;
    }
    Ok(())
}

/// App `app_id`'s mirrored function pauses in force (`expires_at` not yet
/// passed), its own switch as a pause of [`APP_KEY`]: what a reconcile
/// compares with the app's pauses in force. A row
/// past its `expires_at` holds nothing, and `purge_expired_pauses` removes it
/// as it does any pause, so a pause running out is not a difference.
pub async fn mirrored(
    db: &impl ConnectionTrait,
    app_id: &str,
) -> Result<Vec<FunctionPause>, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        scope: String,
        function: String,
        reason: String,
        paused_by: String,
        paused_at: DateTime<chrono::FixedOffset>,
        expires_at: Option<DateTime<chrono::FixedOffset>>,
    }
    let rows = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!(
            "SELECT scope, \
                    CASE WHEN scope = '{APP_SCOPE}' THEN '{APP_KEY}' \
                         ELSE substr(target, strpos(target, '/') + 1) END AS function, \
                    reason, paused_by, paused_at, expires_at \
             FROM agentic_queue_pauses \
             WHERE {own} \
               AND (expires_at IS NULL OR expires_at > now()) \
             ORDER BY target",
            own = own_rows_sql(),
        ),
        [app_id.into()],
    ))
    .all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| FunctionPause {
            function: r.function,
            cron_only: r.scope == SCHEDULE_SCOPE,
            reason: r.reason,
            paused_by: r.paused_by,
            paused_at: r.paused_at.with_timezone(&Utc),
            until: r.expires_at.map(|at| at.with_timezone(&Utc)),
        })
        .collect())
}

/// The apps that have a mirrored function pause or app switch, live or not:
/// one side of what a reconcile walks.
pub async fn mirrored_apps(db: &impl ConnectionTrait) -> Result<Vec<String>, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        app_id: String,
    }
    Ok(Row::find_by_statement(Statement::from_string(
        DatabaseBackend::Postgres,
        format!(
            "SELECT DISTINCT split_part(target, '/', 1) AS app_id FROM agentic_queue_pauses \
             WHERE scope IN ('{SCOPE}', '{SCHEDULE_SCOPE}', '{APP_SCOPE}')"
        ),
    ))
    .all(db)
    .await?
    .into_iter()
    .map(|r| r.app_id)
    .collect())
}

/// Whether two lists of pauses hold the same: the same functions, scopes,
/// reasons and holders, and ends within a second (a stored instant is
/// microseconds; the console's map keeps what it was given). When each was
/// set is not compared: it holds nothing.
pub fn same_holds(a: &[FunctionPause], b: &[FunctionPause]) -> bool {
    let key = |p: &FunctionPause| {
        (
            p.function.clone(),
            p.cron_only,
            p.reason.clone(),
            p.paused_by.clone(),
        )
    };
    let mut a: Vec<&FunctionPause> = a.iter().collect();
    let mut b: Vec<&FunctionPause> = b.iter().collect();
    a.sort_by_key(|p| key(p));
    b.sort_by_key(|p| key(p));
    a.len() == b.len()
        && a.iter().zip(&b).all(|(x, y)| {
            key(x) == key(y)
                && match (x.until, y.until) {
                    (None, None) => true,
                    (Some(x), Some(y)) => (x - y).num_milliseconds().abs() < 1000,
                    _ => false,
                }
        })
}

/// Whether a run of `function` in app `app_id` started by `trigger` would be
/// held by a function pause in force, or by the app's or its org's pause: the
/// test a cron fire makes before it is queued, so that while it is held one
/// fire waits (`function_schedule::fire`). The same rule as the selections'
/// arms.
pub async fn holds(
    db: &impl ConnectionTrait,
    app_id: &str,
    function: &str,
    trigger: Option<&str>,
) -> Result<bool, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        held: bool,
    }
    let cron = trigger.is_none_or(|t| t == CRON_TRIGGER);
    let row = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!(
            "SELECT EXISTS (SELECT 1 FROM agentic_queue_pauses p \
             WHERE (p.expires_at IS NULL OR p.expires_at > now()) \
               AND ((p.target = $1 \
                     AND (p.scope = '{SCOPE}' OR ($2 AND p.scope = '{SCHEDULE_SCOPE}'))) \
                    OR (p.target = $3 AND p.scope IN ('{APP_SCOPE}', '{ORG_SCOPE}')))) AS held"
        ),
        [target(app_id, function).into(), cron.into(), app_id.into()],
    ))
    .one(db)
    .await?;
    Ok(row.is_some_and(|r| r.held))
}

/// The apps the org's switch holds now: every app with an [`ORG_SCOPE`]
/// row, live or not. One side of the org reconcile.
pub async fn org_mirrored(db: &impl ConnectionTrait) -> Result<Vec<String>, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        target: String,
    }
    Ok(Row::find_by_statement(Statement::from_string(
        DatabaseBackend::Postgres,
        format!(
            "SELECT target FROM agentic_queue_pauses WHERE scope = '{ORG_SCOPE}' ORDER BY target"
        ),
    ))
    .all(db)
    .await?
    .into_iter()
    .map(|r| r.target)
    .collect())
}

/// Hold app `app_id` for its org's switch. A row already there is kept as
/// it is (its id and when it began), so holding twice changes nothing.
/// Whether a row was written.
pub async fn org_hold(
    db: &impl ConnectionTrait,
    app_id: &str,
    reason: &str,
    paused_by: &str,
) -> Result<bool, DbErr> {
    let res = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            format!(
                "INSERT INTO agentic_queue_pauses \
                     (id, scope, target, reason, paused_by, paused_at, expires_at) \
                 VALUES ($1, '{ORG_SCOPE}', $2, $3, $4, now(), NULL) \
                 ON CONFLICT (scope, target) DO NOTHING"
            ),
            [
                uuid::Uuid::new_v4().into(),
                app_id.into(),
                reason.into(),
                paused_by.into(),
            ],
        ))
        .await?;
    Ok(res.rows_affected() > 0)
}

/// Lift the org switch's hold of app `app_id`. Whether a row was removed.
pub async fn org_release(db: &impl ConnectionTrait, app_id: &str) -> Result<bool, DbErr> {
    let res = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            format!("DELETE FROM agentic_queue_pauses WHERE scope = '{ORG_SCOPE}' AND target = $1"),
            [app_id.into()],
        ))
        .await?;
    Ok(res.rows_affected() > 0)
}

/// End runs `ids`, dropped from a lifted pause, `cancelled` with `message`,
/// on the transaction that lifted it. Their queue rows were cancelled by
/// `oxy_airconductor::crud::cancel_held_runs`, which chose them; this is the
/// run's half, through the run ledger's own write, so nothing retries a run
/// and nothing counts it as a failure.
pub async fn end_discarded(
    db: &impl ConnectionTrait,
    ids: &[String],
    message: &str,
) -> Result<(), DbErr> {
    for id in ids {
        crate::lifecycle::crud::transition_run_in(db, id, "cancelled", None, None, Some(message))
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_names_the_app_and_the_function_in_every_environment() {
        assert_eq!(target("a1", "sync"), "a1/sync");
    }

    fn pause(function: &str, until_ms: Option<i64>) -> FunctionPause {
        let at = DateTime::<Utc>::from_timestamp(1_800_000_000, 0).unwrap();
        FunctionPause {
            function: function.into(),
            cron_only: false,
            reason: "r".into(),
            paused_by: "ana".into(),
            paused_at: at,
            until: until_ms.map(|ms| at + chrono::Duration::milliseconds(ms)),
        }
    }

    /// Order and when a pause was set do not count; a different function,
    /// scope or end does. An end stored to the microsecond is the same end.
    #[test]
    fn same_holds_compares_what_holds() {
        let mut later = pause("a", Some(60_000));
        later.paused_at += chrono::Duration::hours(1);
        assert!(same_holds(
            &[pause("b", None), pause("a", Some(60_000))],
            &[later, pause("b", None)]
        ));
        assert!(same_holds(
            &[pause("a", Some(60_000))],
            &[pause("a", Some(60_000))]
        ));
        assert!(same_holds(
            &[pause("a", Some(60_000))],
            &[pause("a", Some(60_001))]
        ));
        assert!(!same_holds(
            &[pause("a", None)],
            &[pause("a", Some(60_000))]
        ));
        assert!(!same_holds(&[pause("a", None)], &[]));
        let mut cron = pause("a", None);
        cron.cron_only = true;
        assert!(!same_holds(&[pause("a", None)], &[cron]));
    }
}
