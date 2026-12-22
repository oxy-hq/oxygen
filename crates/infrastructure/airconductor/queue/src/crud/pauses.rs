//! An operator's pause of the queue: start nothing new.
//!
//! A pause is a row in `agentic_queue_pauses` (runtime migration
//! `AddQueueOperatorTables`) naming the whole queue, one run kind
//! (`agentic_runs.source_type`) or one workspace. It is enforced where a
//! process decides which run to drive next, [`super::recovery`]'s two
//! selections, and nowhere else:
//!
//! - **A run already being driven finishes.** A pause is not a cancel: the
//!   claim scoped to a root (`claim_task_under_root`) does not read it, so a
//!   tree in flight keeps claiming its own children.
//! - **A run a request drives itself is not held.** A chat a replica drives
//!   directly (`scope_owned` rows) never passes through a selection. Holding
//!   it would hang a person's request, which is a worse outage than the one a
//!   pause is for.
//! - **Nothing is lost.** A held run's row stays `queued` and untouched, so
//!   lifting the pause (deleting the row, or `expires_at` passing) is all it
//!   takes: the next selection, at most a second later, returns it.
//!
//! **An app's hold is a pause too** (scope `app`, runtime migration
//! `AddQueueAppHolds`): an app environment holding its own queued work, its
//! target the run's `agentic_runs.app_scope` (`<app_id>/<environment>`). It
//! holds exactly as a staff pause does, by not being selected. A run whose
//! `app_scope` is NULL (every run that is not an app function's) is never
//! matched by it. Unlike a staff pause it is routine and may last days, so
//! [`count_active_pauses`] leaves it out: that count is the forgotten-pause
//! signal, and a held app is not one.
//!
//! **An operator's pause of one app function holds too** (scopes
//! `app_function` and `app_function_schedule`, runtime migration
//! `AddQueueFunctionPauses`). The operator sets it on the app
//! (`apps.function_pauses`, the custom-app console's functions access), and
//! that write mirrors each pause in force here, in its own transaction
//! (`agentic_runtime::function_hold`): the app row stays the record, the
//! row here is what the selections read. The target is `<app_id>/<function>`,
//! every environment of the app, as the pause holds at admission; it matches
//! a run through its `app_scope`'s app id and its `app_function_name`.
//! `app_function_schedule` is a pause of the function's cron fires only: it
//! matches a run whose `metadata.trigger` is `scheduled`, or absent, which is
//! what admission reads as a cron fire (`QueuedTrigger::from_label`). Like an
//! app's hold, it is left out of [`count_active_pauses`]: its home is the
//! app's console, and an `until` is optional there.
//!
//! **So does an operator's pause of a whole app, or of a whole org's apps**
//! (scopes `app_functions_paused` and `org_functions_paused`, runtime
//! migration `AddQueueAppPauses`). The first mirrors the app's own switch
//! (`apps.functions_paused`), written by the same console write as a function
//! pause; the second mirrors the org's `pause_app_functions` kill switch, one
//! row per app of a stopped org, written by the reconcile every serve process
//! runs, since the flag has no write of its own to ride on. Both name the app
//! alone (target `<app_id>`) and match a run through its `app_scope`'s app id,
//! every environment, as admission refuses them. The queue never learns which
//! org an app is in. Both are left out of [`count_active_pauses`] too: their
//! homes are the app's console and the flag.
//!
//! The predicate is `EXISTS` over a table that holds a row per pause in force:
//! none outside an incident, plus one per app environment holding its work,
//! one per function an operator paused, and one per app an operator (or its
//! org's switch) paused. Every arm is an equality on `(scope, target)`, its
//! `UNIQUE` index.

use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, FromQueryResult, Statement};

/// Whether root run `run_alias` (a row of `agentic_runs`) is held by an
/// unexpired pause, as a SQL boolean expression. The one definition of what a
/// pause covers: the selections negate it, and the staff console shows it.
pub fn run_is_paused_sql(run_alias: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM agentic_queue_pauses p \
         WHERE (p.expires_at IS NULL OR p.expires_at > now()) \
           AND {})",
        pause_matches_run_sql("p", run_alias)
    )
}

/// Whether pause `pause_alias` names root run `run_alias`, whatever its
/// expiry, as a SQL boolean expression: the scopes and what each matches.
/// [`run_is_paused_sql`] adds the expiry; the staff console counts each
/// pause's held runs with it.
pub fn pause_matches_run_sql(pause_alias: &str, run_alias: &str) -> String {
    let p = pause_alias;
    format!(
        "({p}.scope = 'all' \
          OR ({p}.scope = 'source_type' AND {p}.target = {run_alias}.source_type) \
          OR ({p}.scope = 'workspace' AND {p}.target = {run_alias}.workspace_id::text) \
          OR ({p}.scope = '{APP_SCOPE}' AND {p}.target = {run_alias}.app_scope) \
          OR ({p}.scope IN ('{APP_FUNCTION_SCOPE}', '{APP_FUNCTION_SCHEDULE_SCOPE}') \
              AND {p}.target = {target} \
              AND ({p}.scope = '{APP_FUNCTION_SCOPE}' \
                   OR COALESCE({run_alias}.metadata->>'trigger', 'scheduled') = 'scheduled')) \
          OR ({p}.scope IN ('{APP_FUNCTIONS_PAUSED_SCOPE}', '{ORG_FUNCTIONS_PAUSED_SCOPE}') \
              AND {p}.target = {app}))",
        target = function_target_sql(run_alias),
        app = app_id_sql(run_alias),
    )
}

/// The app id of root run `run_alias`, as SQL: `app_scope`'s first part. NULL
/// (so no pause matches) for a run without `app_scope`.
fn app_id_sql(run_alias: &str) -> String {
    format!("split_part({run_alias}.app_scope, '/', 1)")
}

/// The target a function pause names for root run `run_alias`, as SQL:
/// `<app_id>/<function>`, the app id being `app_scope`'s first part. NULL
/// (so no pause matches) for a run without `app_scope` or
/// `app_function_name`.
fn function_target_sql(run_alias: &str) -> String {
    format!("split_part({run_alias}.app_scope, '/', 1) || '/' || {run_alias}.app_function_name")
}

/// The scope of an app's hold of its own queued work (see the module docs).
pub const APP_SCOPE: &str = "app";

/// The scope of an operator's pause of one app function, every way it is
/// queued (see the module docs). Target `<app_id>/<function>`.
pub const APP_FUNCTION_SCOPE: &str = "app_function";

/// The scope of an operator's pause of one app function's cron fires only.
/// Target `<app_id>/<function>`.
pub const APP_FUNCTION_SCHEDULE_SCOPE: &str = "app_function_schedule";

/// The scope of an operator's pause of every function of one app, the app's
/// own switch (`apps.functions_paused`; see the module docs). Target
/// `<app_id>`.
pub const APP_FUNCTIONS_PAUSED_SCOPE: &str = "app_functions_paused";

/// The scope of the org's kill switch (`pause_app_functions`) as it holds one
/// app of the org (see the module docs). Target `<app_id>`.
pub const ORG_FUNCTIONS_PAUSED_SCOPE: &str = "org_functions_paused";

/// The scopes whose rows are written by an app, or mirrored from an app's
/// pauses or its org's switch, rather than set in the queue's own pause
/// control.
pub const APP_SCOPES: [&str; 5] = [
    APP_SCOPE,
    APP_FUNCTION_SCOPE,
    APP_FUNCTION_SCHEDULE_SCOPE,
    APP_FUNCTIONS_PAUSED_SCOPE,
    ORG_FUNCTIONS_PAUSED_SCOPE,
];

/// The [`APP_SCOPES`], quoted, for an `IN` list.
fn app_scopes_sql() -> String {
    APP_SCOPES
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Pauses an operator set in the queue's own control, as a SQL boolean over
/// `agentic_queue_pauses` alias `pause_alias`: every scope but an app's hold
/// and the mirrors of a function's, an app's and an org's pause. What the
/// forgotten-pause gauge counts.
pub fn staff_pause_sql(pause_alias: &str) -> String {
    format!("{pause_alias}.scope NOT IN ({})", app_scopes_sql())
}

/// Whether root run `run_alias` is held by an app's hold, or an operator's
/// function, app or org pause in force, as a SQL boolean expression: the work the
/// queue-age gauge leaves out, since it waits on purpose and the
/// forgotten-pause count does not see what holds it.
pub fn run_is_app_held_sql(run_alias: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM agentic_queue_pauses h \
         WHERE (h.expires_at IS NULL OR h.expires_at > now()) \
           AND h.scope IN ({}) \
           AND {})",
        app_scopes_sql(),
        pause_matches_run_sql("h", run_alias)
    )
}

/// How many operator pauses are in force. Zero outside an incident; a
/// non-zero value that stays is a pause somebody forgot. An app's hold is not
/// counted: it is the app's own and may rightly last days. Nor is a function
/// or app pause: it is set, shown and lifted in the app's console. Nor is an
/// org's: its home is the `pause_app_functions` flag.
pub async fn count_active_pauses(db: &impl ConnectionTrait) -> Result<u64, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        active: i64,
    }
    let row = Row::find_by_statement(Statement::from_string(
        DatabaseBackend::Postgres,
        format!(
            "SELECT count(*) AS active FROM agentic_queue_pauses p \
             WHERE (p.expires_at IS NULL OR p.expires_at > now()) AND {}",
            staff_pause_sql("p")
        ),
    ))
    .one(db)
    .await?;
    Ok(row.map_or(0, |r| u64::try_from(r.active).unwrap_or(0)))
}

/// Delete pauses whose `expires_at` passed more than a day ago. An expired
/// pause already holds nothing; the row is kept a day so the console can show
/// that a pause ran out rather than that it never existed.
pub async fn purge_expired_pauses(db: &impl ConnectionTrait) -> Result<u64, DbErr> {
    let res = db
        .execute_raw(Statement::from_string(
            DatabaseBackend::Postgres,
            "DELETE FROM agentic_queue_pauses \
             WHERE expires_at IS NOT NULL AND expires_at < now() - interval '1 day'",
        ))
        .await?;
    Ok(res.rows_affected())
}

/// The queued root runs that the pause `(scope, target)` holds and that would
/// start once it is lifted, as SQL over a `$1` scope and `$2` target: the run
/// selection's own shape ([`super::recovery::find_pending_global_runs`]), so
/// nothing a lift would not release is named.
///
/// - a root run in a pending status, with a `queued`, non-scope-owned row of
///   its tree, and no `claimed` one: nothing of it runs now;
/// - no live driver lease: no process is driving it;
/// - matched by the pause through [`pause_matches_run_sql`], whether or not its
///   row is stored (a pause an older build set has none);
/// - held by no other pause in force: a run another pause still holds (a
///   function pause, an app's own hold, an org's switch, an operator's queue
///   pause) is that pause's, and lifting this one would not start it.
///
/// The run rows are locked, skipping any a driver holds.
fn held_runs_sql() -> String {
    use agentic_core::airconductor::DRIVER_LEASE_TTL_SECS;
    format!(
        "SELECT r.id FROM agentic_runs r \
         WHERE r.id IN ( \
             SELECT q.root_task_id FROM agentic_task_queue q \
             WHERE q.queue_status = 'queued' AND q.scope_owned = FALSE) \
           AND r.parent_run_id IS NULL \
           AND r.task_status IN ({statuses}) \
           AND (r.driver_id IS NULL OR r.driver_heartbeat_at IS NULL \
                OR r.driver_heartbeat_at < now() - make_interval(secs => {DRIVER_LEASE_TTL_SECS})) \
           AND NOT EXISTS (SELECT 1 FROM agentic_task_queue c \
                           WHERE c.root_task_id = r.id AND c.queue_status = 'claimed') \
           AND EXISTS (SELECT 1 FROM (SELECT $1::text AS scope, $2::text AS target) p \
                       WHERE {this}) \
           AND NOT EXISTS (SELECT 1 FROM agentic_queue_pauses o \
                           WHERE (o.expires_at IS NULL OR o.expires_at > now()) \
                             AND NOT (o.scope = $1 AND o.target = $2) \
                             AND {other}) \
         ORDER BY r.id \
         FOR UPDATE OF r SKIP LOCKED",
        statuses = super::recovery::pending_global_status_sql(),
        this = pause_matches_run_sql("p", "r"),
        other = pause_matches_run_sql("o", "r"),
    )
}

/// Cancel the `queued` queue rows of every run the pause `(scope, target)`
/// holds that lifting it would start (see [`held_runs_sql`]), and answer
/// their ids: the queue's half of dropping a pause's backlog instead of
/// starting it. Call it on the transaction that lifts the pause, before its
/// row goes, so no selection can claim one of them in between; the caller
/// ends each run in the same transaction (`agentic_runtime::function_hold::
/// end_discarded`), since a run left non-terminal with no queued row would
/// never be selected again. Never touches a running run, or one another pause
/// still holds.
pub async fn cancel_held_runs(
    db: &impl ConnectionTrait,
    scope: &str,
    target: &str,
) -> Result<Vec<String>, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        id: String,
    }
    let ids: Vec<String> = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        held_runs_sql(),
        [scope.into(), target.into()],
    ))
    .all(db)
    .await?
    .into_iter()
    .map(|r| r.id)
    .collect();
    for id in &ids {
        db.execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE agentic_task_queue SET queue_status = 'cancelled', updated_at = now() \
             WHERE root_task_id = $1 AND queue_status = 'queued'",
            [id.as_str().into()],
        ))
        .await?;
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The alias is the caller's; a predicate that named `r` itself would
    /// silently read another table's columns under a different alias.
    #[test]
    fn the_predicate_reads_the_run_through_the_given_alias() {
        let sql = run_is_paused_sql("runs");
        assert!(sql.contains("runs.source_type"), "{sql}");
        assert!(sql.contains("runs.workspace_id::text"), "{sql}");
        assert!(!sql.contains(" r."), "{sql}");
    }

    /// An app's hold reads the run's `app_scope`, through the given alias; a
    /// run with none (NULL) is never equal to a target, so no hold matches it.
    #[test]
    fn an_app_hold_matches_the_runs_app_scope() {
        let sql = run_is_paused_sql("runs");
        assert!(
            sql.contains("p.scope = 'app' AND p.target = runs.app_scope"),
            "{sql}"
        );
    }

    #[test]
    fn the_forgotten_pause_count_leaves_app_holds_out() {
        assert_eq!(
            staff_pause_sql("p"),
            "p.scope NOT IN ('app', 'app_function', 'app_function_schedule', \
             'app_functions_paused', 'org_functions_paused')"
        );
    }

    /// An app or org pause matches a run by its app alone (the first part of
    /// `app_scope`, so every environment and every function and trigger),
    /// through the given alias.
    #[test]
    fn an_app_or_org_pause_matches_the_runs_app() {
        let sql = run_is_paused_sql("runs");
        assert!(
            sql.contains(
                "p.scope IN ('app_functions_paused', 'org_functions_paused') \
              AND p.target = split_part(runs.app_scope, '/', 1)"
            ),
            "{sql}"
        );
    }

    /// A function pause matches a run by its app (the first part of
    /// `app_scope`, so every environment) and its function, through the given
    /// alias; its schedule-only scope adds the cron test admission uses.
    #[test]
    fn a_function_pause_matches_the_runs_app_and_function() {
        let sql = run_is_paused_sql("runs");
        assert!(
            sql.contains(
                "p.target = split_part(runs.app_scope, '/', 1) || '/' || runs.app_function_name"
            ),
            "{sql}"
        );
        assert!(
            sql.contains("p.scope IN ('app_function', 'app_function_schedule')"),
            "{sql}"
        );
        assert!(
            sql.contains("COALESCE(runs.metadata->>'trigger', 'scheduled') = 'scheduled'"),
            "{sql}"
        );
    }

    /// What the age gauge leaves out: the app scopes only, unexpired, matched
    /// by the selections' own predicate.
    #[test]
    fn the_app_held_test_reads_only_app_scopes() {
        let sql = run_is_app_held_sql("r");
        assert!(
            sql.contains(
                "h.scope IN ('app', 'app_function', 'app_function_schedule', \
                 'app_functions_paused', 'org_functions_paused')"
            ),
            "{sql}"
        );
        assert!(
            sql.contains("h.expires_at IS NULL OR h.expires_at > now()"),
            "{sql}"
        );
        assert!(sql.contains("h.target = r.app_scope"), "{sql}");
    }

    /// What a discard drops is what a lift releases: matched by the lifted
    /// pause, held by no other, nothing of it running.
    #[test]
    fn a_discard_names_only_what_the_lift_releases() {
        let sql = held_runs_sql();
        assert!(sql.contains("c.queue_status = 'claimed'"), "{sql}");
        assert!(
            sql.contains("NOT (o.scope = $1 AND o.target = $2)"),
            "{sql}"
        );
        assert!(sql.contains("r.parent_run_id IS NULL"), "{sql}");
        assert!(sql.contains("FOR UPDATE OF r SKIP LOCKED"), "{sql}");
        assert!(
            sql.contains("p.target = split_part(r.app_scope, '/', 1)"),
            "{sql}"
        );
    }

    #[test]
    fn an_expired_pause_holds_nothing() {
        assert!(run_is_paused_sql("r").contains("p.expires_at IS NULL OR p.expires_at > now()"));
    }
}
