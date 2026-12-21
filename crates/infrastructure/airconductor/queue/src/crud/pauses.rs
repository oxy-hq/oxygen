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
//! The predicate is `EXISTS` over a table that holds a row per pause in force:
//! none outside an incident, plus one per app environment holding its work.
//! Every arm is an equality on `(scope, target)`, its `UNIQUE` index.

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
          OR ({p}.scope = '{APP_SCOPE}' AND {p}.target = {run_alias}.app_scope))"
    )
}

/// The scope of an app's hold of its own queued work (see the module docs).
pub const APP_SCOPE: &str = "app";

/// Pauses an operator set, as a SQL boolean over `agentic_queue_pauses` alias
/// `pause_alias`: every scope but an app's hold. What the forgotten-pause
/// gauge counts.
pub fn staff_pause_sql(pause_alias: &str) -> String {
    format!("{pause_alias}.scope <> '{APP_SCOPE}'")
}

/// How many operator pauses are in force. Zero outside an incident; a
/// non-zero value that stays is a pause somebody forgot. An app's hold is not
/// counted: it is the app's own and may rightly last days.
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
        assert_eq!(staff_pause_sql("p"), "p.scope <> 'app'");
    }

    #[test]
    fn an_expired_pause_holds_nothing() {
        assert!(run_is_paused_sql("r").contains("p.expires_at IS NULL OR p.expires_at > now()"));
    }
}
