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
//! The predicate is `NOT EXISTS` over a table that is empty except during an
//! incident, so the selections that run every second pay one empty-table probe.

use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, FromQueryResult, Statement};

/// Whether root run `run_alias` (a row of `agentic_runs`) is held by an
/// unexpired pause, as a SQL boolean expression. The one definition of what a
/// pause covers: the selections negate it, and the staff console shows it.
pub fn run_is_paused_sql(run_alias: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM agentic_queue_pauses p \
         WHERE (p.expires_at IS NULL OR p.expires_at > now()) \
           AND (p.scope = 'all' \
                OR (p.scope = 'source_type' AND p.target = {run_alias}.source_type) \
                OR (p.scope = 'workspace' AND p.target = {run_alias}.workspace_id::text)))"
    )
}

/// How many pauses are in force. Zero outside an incident; a non-zero value
/// that stays is a pause somebody forgot.
pub async fn count_active_pauses(db: &impl ConnectionTrait) -> Result<u64, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        active: i64,
    }
    let row = Row::find_by_statement(Statement::from_string(
        DatabaseBackend::Postgres,
        "SELECT count(*) AS active FROM agentic_queue_pauses \
         WHERE expires_at IS NULL OR expires_at > now()",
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

    #[test]
    fn an_expired_pause_holds_nothing() {
        assert!(run_is_paused_sql("r").contains("p.expires_at IS NULL OR p.expires_at > now()"));
    }
}
