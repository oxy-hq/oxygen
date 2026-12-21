//! Concurrency groups: how many runs of one group are leased, and the lock
//! that admits the next.
//!
//! A run is in a group when its row names one (`agentic_runs.concurrency_key`
//! with `concurrency_max`, runtime migration `AddRunConcurrencyGroup`;
//! `agentic_core::concurrency_group`). A row that names none, which is every
//! row a build without groups wrote, is selected and leased as before.
//!
//! **In flight means leased**, as for lanes ([`super::lanes`]): a root run
//! counts while a live driver holds its lease. The count reads
//! `idx_agentic_runs_group_leased`, which holds only leased roots in a group,
//! so it is bounded by what is running and not by the retention window.
//!
//! **Two places read a group**, as for lanes:
//!
//! - [`group_room`], at selection: a snapshot of the groups the selection's
//!   runs are in, so a full group's backlog costs no per-run work. Read only
//!   when a selected run is in a group, so a deployment without groups pays
//!   nothing.
//! - [`try_lock_group`] with [`group_in_flight`], at the lease, in the
//!   transaction that takes the driver lease. This is the limit. The lease
//!   also refuses a run that is [`not_yet_due`], since not every path to it
//!   passes a selection (the startup pass resumes every open root).
//!
//! **What fails open.** A NULL column is no group. A group read from the row
//! is known, so a count or a lock that fails holds the run for the next tick
//! rather than driving it past a limit nobody could check.

use agentic_core::airconductor::StuckRun;
use agentic_core::concurrency_group::{ConcurrencyGroup, GroupRoom};
use agentic_core::lane::{LaneMap, LaneRoom};
use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, FromQueryResult, Statement};

use super::lanes::{count, lane_room, leased_sql, ttl};

/// The prefix of a group's advisory-lock key. A lane's is `oxy_queue_lane:`,
/// so a group named like a lane never shares its lock.
const LOCK_PREFIX: &str = "oxy_queue_group:";

/// Leased runs in a group, as a SQL boolean over run `r`, with the group's
/// key compared by `key` (`= $2`, `= ANY($2)`). Spelled so
/// `idx_agentic_runs_group_leased`'s predicate (`concurrency_key IS NOT NULL
/// AND parent_run_id IS NULL AND driver_id IS NOT NULL`) is implied term by
/// term: the first is written out rather than left to the planner to derive
/// from a bound array, and [`leased_sql`] writes the other two.
fn group_leased_sql(key: &str) -> String {
    format!(
        "r.concurrency_key IS NOT NULL AND r.concurrency_key {key} AND {}",
        leased_sql("r", "$1")
    )
}

/// The group run `run_id` is in, from its row. `None` when it is in none, or
/// when there is no such run.
pub async fn run_group(
    db: &impl ConnectionTrait,
    run_id: &str,
) -> Result<Option<ConcurrencyGroup>, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        concurrency_key: Option<String>,
        concurrency_max: Option<i32>,
    }
    let row = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT concurrency_key, concurrency_max FROM agentic_runs WHERE id = $1",
        [run_id.into()],
    ))
    .one(db)
    .await?;
    Ok(row.and_then(|r| ConcurrencyGroup::from_columns(r.concurrency_key, r.concurrency_max)))
}

/// Is all of run `run_id`'s queued work still ahead of its `available_at`?
/// `false` when some of it is due, and when none of it is queued (a run being
/// re-leased mid-flight). A run in a group that is not due takes no place:
/// leased, it would hold one for its whole delay.
pub async fn not_yet_due(db: &impl ConnectionTrait, run_id: &str) -> Result<bool, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        not_yet_due: Option<bool>,
    }
    let row = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT min(available_at) > now() AS not_yet_due FROM agentic_task_queue \
         WHERE root_task_id = $1 AND queue_status = 'queued' AND scope_owned = false",
        [run_id.into()],
    ))
    .one(db)
    .await?;
    Ok(row.and_then(|r| r.not_yet_due).unwrap_or(false))
}

/// What the groups of `pending` leave. No read at all when no run of
/// `pending` is in a group.
pub async fn group_room(
    db: &impl ConnectionTrait,
    pending: &[StuckRun],
) -> Result<GroupRoom, DbErr> {
    let keys = GroupRoom::keys_of(pending);
    if keys.is_empty() {
        return Ok(GroupRoom::empty());
    }
    #[derive(FromQueryResult)]
    struct Row {
        concurrency_key: String,
        in_flight: i64,
    }
    let leased = group_leased_sql("= ANY($2)");
    let rows = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!(
            "SELECT r.concurrency_key, count(*)::bigint AS in_flight \
             FROM agentic_runs r WHERE {leased} GROUP BY 1"
        ),
        [ttl(), keys.into()],
    ))
    .all(db)
    .await?;
    Ok(GroupRoom::new(
        rows.into_iter()
            .map(|r| (r.concurrency_key, count(r.in_flight))),
    ))
}

/// The room for one selection of `pending`: the lanes' limits and the
/// groups' places. Each half fails its own way: limits that cannot be read
/// are no limits, and group counts that cannot be read hold every run in a
/// group (see the module docs).
pub async fn selection_room(
    db: &impl ConnectionTrait,
    lanes: &LaneMap,
    pending: &[StuckRun],
) -> LaneRoom {
    let room = match lane_room(db, lanes).await {
        Ok(room) => room,
        Err(e) => {
            tracing::warn!(target: "recovery", error = %e, "lane limits could not be read; selecting without them");
            LaneRoom::unlimited()
        }
    };
    let groups = match group_room(db, pending).await {
        Ok(groups) => groups,
        Err(e) => {
            tracing::warn!(target: "recovery", error = %e, "concurrency groups could not be counted; holding their runs for the next tick");
            GroupRoom::unreadable()
        }
    };
    room.with_groups(groups)
}

/// Take the lock of group `key` for the rest of this transaction, if nobody
/// holds it. `false` means another process is admitting to the group right
/// now: leave the run for the next tick. Never waits.
///
/// Its own statement, as [`super::lanes::try_lock_lane`] is and for the same
/// reason: under `READ COMMITTED` the count that follows takes a new snapshot,
/// after the previous holder's commit.
pub async fn try_lock_group(txn: &impl ConnectionTrait, key: &str) -> Result<bool, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        locked: bool,
    }
    let row = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT pg_try_advisory_xact_lock(hashtextextended($1, 0)) AS locked",
        [format!("{LOCK_PREFIX}{key}").into()],
    ))
    .one(txn)
    .await?;
    Ok(row.is_some_and(|r| r.locked))
}

/// How many runs of group `key` are leased, not counting `except_run` (the
/// run being admitted, which must not count against itself when re-leased).
pub async fn group_in_flight(
    db: &impl ConnectionTrait,
    key: &str,
    except_run: &str,
) -> Result<u32, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        in_flight: i64,
    }
    let leased = group_leased_sql("= $2");
    let row = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!(
            "SELECT count(*)::bigint AS in_flight FROM agentic_runs r \
             WHERE {leased} AND r.id <> $3"
        ),
        [ttl(), key.into(), except_run.into()],
    ))
    .one(db)
    .await?;
    Ok(row.map_or(0, |r| count(r.in_flight)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The count must imply the partial index's predicate, written in the
    /// runtime migration `AddRunConcurrencyGroup` as
    /// `concurrency_key IS NOT NULL AND parent_run_id IS NULL AND driver_id IS
    /// NOT NULL`, or the planner reads the table.
    #[test]
    fn the_count_implies_the_indexs_predicate() {
        for key in ["= $2", "= ANY($2)"] {
            let sql = group_leased_sql(key);
            assert!(
                sql.starts_with(&format!(
                    "r.concurrency_key IS NOT NULL AND r.concurrency_key {key} AND "
                )),
                "{sql}"
            );
            assert!(sql.contains("r.parent_run_id IS NULL"), "{sql}");
            assert!(sql.contains("r.driver_id IS NOT NULL"), "{sql}");
        }
    }

    #[test]
    fn a_group_and_a_lane_of_one_name_lock_apart() {
        assert_ne!(LOCK_PREFIX, "oxy_queue_lane:");
    }
}
