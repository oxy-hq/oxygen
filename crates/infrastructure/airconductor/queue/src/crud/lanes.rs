//! Lane limits: how many runs of a lane may be in flight, fleet-wide.
//!
//! A lane is a named group of run kinds (`agentic_core::lane`). An operator
//! may cap one, in `agentic_queue_lane_limits` (runtime migration
//! `AddQueueLaneLimits`): at most N of its runs in flight across every node,
//! and at most M of those from one workspace. A lane with no row, or a row
//! with both numbers NULL, is not limited, and a deployment with no limits
//! selects and leases exactly as it did before the table existed.
//!
//! **In flight means leased.** A root run counts while a driver holds its
//! lease and is heartbeating it (`agentic_runs.driver_id`, fresh within
//! [`DRIVER_LEASE_TTL_SECS`]). A run finishing clears its lease, and a driver
//! that died stops counting when its heartbeat goes stale. After a database
//! outage every lease reads as live for one TTL, as in the selections: a
//! lease nobody could renew is not a lapsed one. A run a request drives
//! itself (a chat) holds a lease too, so it counts toward its lane, but it
//! never passes a selection and is never held.
//!
//! **Two places read a limit**, and they are not the same strength:
//!
//! - [`lane_room`], at selection. A snapshot, so a process stops doing
//!   per-run work every tick for a backlog that cannot start. Two processes
//!   reading it together can both pick the run that takes the last place.
//! - [`try_lock_lane`] with [`lane_in_flight`], at the lease. The caller
//!   holds the lane's advisory lock for the transaction in which it counts
//!   and takes the driver lease, so a second process counts only after the
//!   first has committed. This is the limit.
//!
//! **Nothing is lost by being held.** A held run keeps `driver_id IS NULL`
//! and its row stays `queued`, so raising the limit, or a run ending, is all
//! it takes: the next selection returns it.

use std::collections::HashMap;

use agentic_core::airconductor::DRIVER_LEASE_TTL_SECS;
use agentic_core::lane::{DEFAULT_LANE, LaneLimit, LaneMap, LaneRoom};
use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, FromQueryResult, Statement};
use uuid::Uuid;

use super::recovery::pending_global_status_sql;

/// The lane of run `column` (a `source_type`), as a SQL text expression.
///
/// Names are written as literals: [`LaneMap::new`] accepts only lower-case
/// snake case, so there is nothing to escape.
pub fn lane_sql(lanes: &LaneMap, column: &str) -> String {
    let mut by_lane: Vec<(&str, Vec<&str>)> = Vec::new();
    for lane in lanes.lanes() {
        let kinds = lanes.kinds_of(lane);
        if !kinds.is_empty() {
            by_lane.push((lane, kinds));
        }
    }
    if by_lane.is_empty() {
        return format!("'{DEFAULT_LANE}'");
    }
    let arms: String = by_lane
        .iter()
        .map(|(lane, kinds)| {
            let list = kinds
                .iter()
                .map(|kind| format!("'{kind}'"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("WHEN {column} IN ({list}) THEN '{lane}' ")
        })
        .collect();
    format!("(CASE {arms}ELSE '{DEFAULT_LANE}' END)")
}

/// Is root run `alias` leased by a driver that is alive, as a SQL boolean
/// expression? `ttl` is the placeholder bound to [`DRIVER_LEASE_TTL_SECS`].
pub(super) fn leased_sql(alias: &str, ttl: &str) -> String {
    let since = super::availability::available_since_sql();
    format!(
        "{alias}.parent_run_id IS NULL \
         AND {alias}.driver_id IS NOT NULL \
         AND ({alias}.driver_heartbeat_at >= now() - make_interval(secs => {ttl}) \
              OR {since} >= now() - make_interval(secs => {ttl}))"
    )
}

/// The reverse of [`leased_sql`] for a root: nobody is driving it. Spelled
/// out, as `find_pending_global_runs` spells it, because `NOT` over a lease
/// with no heartbeat on record is NULL, which would drop the row.
fn unleased_sql(alias: &str, ttl: &str) -> String {
    let since = super::availability::available_since_sql();
    format!(
        "({alias}.driver_id IS NULL \
          OR {alias}.driver_heartbeat_at IS NULL \
          OR ({alias}.driver_heartbeat_at < now() - make_interval(secs => {ttl}) \
              AND {since} < now() - make_interval(secs => {ttl})))"
    )
}

pub(super) fn ttl() -> sea_orm::Value {
    (DRIVER_LEASE_TTL_SECS as i32).into()
}

pub(super) fn count(n: i64) -> u32 {
    u32::try_from(n.max(0)).unwrap_or(u32::MAX)
}

fn limit_of_row(max: Option<i32>, per_workspace: Option<i32>) -> LaneLimit {
    let to_u32 = |n: Option<i32>| n.map(|n| u32::try_from(n.max(0)).unwrap_or(0));
    LaneLimit {
        max_in_flight: to_u32(max),
        max_in_flight_per_workspace: to_u32(per_workspace),
    }
}

/// A row of `agentic_queue_lane_limits`.
#[derive(Debug, Clone, PartialEq, Eq, FromQueryResult)]
pub struct LaneLimitRow {
    pub lane: String,
    pub max_in_flight: Option<i32>,
    pub max_in_flight_per_workspace: Option<i32>,
    pub reason: String,
    pub updated_by: Option<String>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

impl LaneLimitRow {
    pub fn limit(&self) -> LaneLimit {
        limit_of_row(self.max_in_flight, self.max_in_flight_per_workspace)
    }
}

/// Every limit row, in lane order.
pub async fn list_lane_limits(db: &impl ConnectionTrait) -> Result<Vec<LaneLimitRow>, DbErr> {
    LaneLimitRow::find_by_statement(Statement::from_string(
        DatabaseBackend::Postgres,
        "SELECT lane, max_in_flight, max_in_flight_per_workspace, reason, updated_by, \
                updated_at \
         FROM agentic_queue_lane_limits ORDER BY lane",
    ))
    .all(db)
    .await
}

/// The limit on `lane`, or `None` when it has none that is set.
pub async fn lane_limit(db: &impl ConnectionTrait, lane: &str) -> Result<Option<LaneLimit>, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        max_in_flight: Option<i32>,
        max_in_flight_per_workspace: Option<i32>,
    }
    let row = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT max_in_flight, max_in_flight_per_workspace \
         FROM agentic_queue_lane_limits WHERE lane = $1",
        [lane.into()],
    ))
    .one(db)
    .await?;
    Ok(row
        .map(|r| limit_of_row(r.max_in_flight, r.max_in_flight_per_workspace))
        .filter(LaneLimit::is_set))
}

/// Set, change or (with both numbers `None`) lift the limit on `lane`.
/// Returns the limit it replaced.
pub async fn set_lane_limit(
    db: &impl ConnectionTrait,
    lane: &str,
    limit: LaneLimit,
    reason: &str,
    updated_by: Option<&str>,
) -> Result<LaneLimit, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        was_max: Option<i32>,
        was_per_workspace: Option<i32>,
    }
    let as_i32 = |n: Option<u32>| n.map(|n| i32::try_from(n).unwrap_or(i32::MAX));
    // `old` reads the row as it was before this statement: a data-modifying
    // CTE and the outer SELECT share one snapshot.
    let row = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "WITH old AS ( \
             SELECT max_in_flight, max_in_flight_per_workspace \
             FROM agentic_queue_lane_limits WHERE lane = $1 \
         ), written AS ( \
             INSERT INTO agentic_queue_lane_limits \
                 (lane, max_in_flight, max_in_flight_per_workspace, reason, updated_by, \
                  updated_at) \
             VALUES ($1, $2, $3, $4, $5, now()) \
             ON CONFLICT (lane) DO UPDATE SET \
                 max_in_flight = EXCLUDED.max_in_flight, \
                 max_in_flight_per_workspace = EXCLUDED.max_in_flight_per_workspace, \
                 reason = EXCLUDED.reason, \
                 updated_by = EXCLUDED.updated_by, \
                 updated_at = now() \
             RETURNING 1 \
         ) \
         SELECT (SELECT max_in_flight FROM old) AS was_max, \
                (SELECT max_in_flight_per_workspace FROM old) AS was_per_workspace \
         FROM written",
        [
            lane.into(),
            as_i32(limit.max_in_flight).into(),
            as_i32(limit.max_in_flight_per_workspace).into(),
            reason.into(),
            updated_by.map(str::to_string).into(),
        ],
    ))
    .one(db)
    .await?;
    Ok(row.map_or_else(LaneLimit::default, |r| {
        limit_of_row(r.was_max, r.was_per_workspace)
    }))
}

/// What the limits leave, for one selection. With no limit set this is one
/// read of a table that is empty until an operator writes to it.
pub async fn lane_room(db: &impl ConnectionTrait, lanes: &LaneMap) -> Result<LaneRoom, DbErr> {
    let limits: Vec<(String, LaneLimit)> = list_lane_limits(db)
        .await?
        .into_iter()
        .map(|row| (row.lane.clone(), row.limit()))
        .filter(|(_, limit)| limit.is_set())
        .collect();
    if limits.is_empty() {
        return Ok(LaneRoom::unlimited());
    }
    #[derive(FromQueryResult)]
    struct Row {
        lane: String,
        workspace_id: Uuid,
        in_flight: i64,
    }
    let lane = lane_sql(lanes, "r.source_type");
    let leased = leased_sql("r", "$1");
    let rows = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!(
            "SELECT {lane} AS lane, r.workspace_id, count(*)::bigint AS in_flight \
             FROM agentic_runs r WHERE {leased} GROUP BY 1, 2"
        ),
        [ttl()],
    ))
    .all(db)
    .await?;
    Ok(LaneRoom::new(
        limits,
        rows.into_iter()
            .map(|r| (r.lane, r.workspace_id, count(r.in_flight))),
    ))
}

/// Take `lane`'s lock for the rest of this transaction, if nobody holds it.
///
/// `false` means another process is deciding an admission to the same lane
/// right now: leave the run for the next tick. Never waits, so a process
/// stalled mid-transaction delays one lane's admissions and blocks nothing.
///
/// Its own statement on purpose. Under `READ COMMITTED` each statement reads
/// a new snapshot, so the count that follows sees whatever the previous
/// holder committed before it let go. Folded into the counting statement, the
/// snapshot would be taken before the lock was.
pub async fn try_lock_lane(txn: &impl ConnectionTrait, lane: &str) -> Result<bool, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        locked: bool,
    }
    let row = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT pg_try_advisory_xact_lock(hashtextextended($1, 0)) AS locked",
        [format!("oxy_queue_lane:{lane}").into()],
    ))
    .one(txn)
    .await?;
    Ok(row.is_some_and(|r| r.locked))
}

/// How many runs of `lane` are in flight, and how many of those are
/// `workspace_id`'s: `(lane, workspace)`. `except_run` is the run being
/// admitted, which must not count against itself when it is re-leased.
pub async fn lane_in_flight(
    db: &impl ConnectionTrait,
    lanes: &LaneMap,
    lane: &str,
    workspace_id: Uuid,
    except_run: &str,
) -> Result<(u32, u32), DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        in_lane: i64,
        in_workspace: i64,
    }
    let lane_of = lane_sql(lanes, "r.source_type");
    let leased = leased_sql("r", "$1");
    let row = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!(
            "SELECT count(*)::bigint AS in_lane, \
                    count(*) FILTER (WHERE r.workspace_id = $3)::bigint AS in_workspace \
             FROM agentic_runs r \
             WHERE {leased} AND {lane_of} = $2 AND r.id <> $4"
        ),
        [ttl(), lane.into(), workspace_id.into(), except_run.into()],
    ))
    .one(db)
    .await?;
    Ok(row.map_or((0, 0), |r| (count(r.in_lane), count(r.in_workspace))))
}

/// One lane, as the console and `/metrics` show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneStat {
    pub lane: String,
    /// Runs a live driver holds.
    pub in_flight: u32,
    /// Runs with queued work that nobody is driving.
    pub waiting: u32,
    /// How long the oldest of those has been queued, in seconds.
    pub oldest_wait_secs: u64,
}

/// Every lane of `lanes`, with what is running and what is waiting in it.
/// Lanes with nothing of either are present, at zero.
pub async fn lane_stats(
    db: &impl ConnectionTrait,
    lanes: &LaneMap,
) -> Result<Vec<LaneStat>, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        lane: String,
        in_flight: i64,
        waiting: i64,
        oldest_wait_secs: i64,
    }
    let lane = lane_sql(lanes, "r.source_type");
    let leased = leased_sql("r", "$1");
    let unleased = unleased_sql("r", "$1");
    let statuses = pending_global_status_sql();
    // `waiting` is the set `find_pending_global_runs` selects from, before a
    // pause or a limit holds any of it.
    let rows = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!(
            "WITH running AS ( \
                 SELECT {lane} AS lane, count(*)::bigint AS in_flight \
                 FROM agentic_runs r WHERE {leased} GROUP BY 1 \
             ), pending AS ( \
                 SELECT r.id, {lane} AS lane, min(q.created_at) AS queued_at \
                 FROM agentic_runs r \
                 JOIN agentic_task_queue q \
                   ON q.root_task_id = r.id \
                  AND q.queue_status = 'queued' \
                  AND q.scope_owned = false \
                 WHERE r.parent_run_id IS NULL \
                   AND r.task_status IN ({statuses}) \
                   AND {unleased} \
                 GROUP BY r.id \
             ), waiting AS ( \
                 SELECT lane, count(*)::bigint AS waiting, \
                        GREATEST(0, FLOOR(EXTRACT(EPOCH FROM now() - min(queued_at))))::bigint \
                            AS oldest_wait_secs \
                 FROM pending GROUP BY 1 \
             ) \
             SELECT COALESCE(running.lane, waiting.lane) AS lane, \
                    COALESCE(running.in_flight, 0)::bigint AS in_flight, \
                    COALESCE(waiting.waiting, 0)::bigint AS waiting, \
                    COALESCE(waiting.oldest_wait_secs, 0)::bigint AS oldest_wait_secs \
             FROM running FULL JOIN waiting ON waiting.lane = running.lane"
        ),
        [ttl()],
    ))
    .all(db)
    .await?;
    let mut by_lane: HashMap<String, LaneStat> = rows
        .into_iter()
        .map(|r| {
            let stat = LaneStat {
                lane: r.lane.clone(),
                in_flight: count(r.in_flight),
                waiting: count(r.waiting),
                oldest_wait_secs: u64::try_from(r.oldest_wait_secs.max(0)).unwrap_or(0),
            };
            (r.lane, stat)
        })
        .collect();
    Ok(lanes
        .lanes()
        .into_iter()
        .map(|lane| {
            by_lane.remove(lane).unwrap_or_else(|| LaneStat {
                lane: lane.to_string(),
                in_flight: 0,
                waiting: 0,
                oldest_wait_secs: 0,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lanes() -> LaneMap {
        LaneMap::new(&[
            ("heavy", &["airway", "airway_backfill_range"]),
            ("sandbox", &["isolation_agent"]),
        ])
    }

    #[test]
    fn a_run_with_no_kind_or_an_unplaced_one_falls_to_the_default_lane() {
        let sql = lane_sql(&lanes(), "r.source_type");
        assert_eq!(
            sql,
            "(CASE WHEN r.source_type IN ('airway', 'airway_backfill_range') THEN 'heavy' \
             WHEN r.source_type IN ('isolation_agent') THEN 'sandbox' \
             ELSE 'default' END)"
        );
        // NULL matches no `IN`, so it takes the ELSE.
        assert_eq!(lane_sql(&LaneMap::default(), "x"), "'default'");
    }

    #[test]
    fn a_lease_counts_only_for_a_root_a_live_driver_holds() {
        let sql = leased_sql("runs", "$1");
        assert!(sql.contains("runs.parent_run_id IS NULL"), "{sql}");
        assert!(sql.contains("runs.driver_id IS NOT NULL"), "{sql}");
        assert!(sql.contains("runs.driver_heartbeat_at >= now()"), "{sql}");
        assert!(sql.contains("agentic_queue_clock"), "{sql}");
        assert!(!sql.contains(" r."), "{sql}");
    }

    #[test]
    fn a_lease_with_no_heartbeat_on_record_is_nobodys() {
        let sql = unleased_sql("r", "$1");
        assert!(sql.contains("r.driver_heartbeat_at IS NULL"), "{sql}");
        assert!(sql.contains("r.driver_id IS NULL"), "{sql}");
    }

    #[test]
    fn a_row_with_no_number_is_not_a_limit() {
        assert!(!limit_of_row(None, None).is_set());
        assert_eq!(limit_of_row(Some(0), None).max_in_flight, Some(0));
        assert_eq!(limit_of_row(Some(-3), Some(2)).max_in_flight, Some(0));
    }
}
