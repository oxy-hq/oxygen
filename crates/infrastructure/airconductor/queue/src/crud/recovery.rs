//! Resume enumeration for the `agentic_runs` table.

use agentic_core::airconductor::{DRIVER_LEASE_TTL_SECS, PENDING_GLOBAL_STATUSES, StuckRun};
use agentic_core::concurrency_group::ConcurrencyGroup;
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

/// Render [`PENDING_GLOBAL_STATUSES`] as the body of a SQL `IN (...)` list.
pub fn pending_global_status_sql() -> String {
    sql_list(&PENDING_GLOBAL_STATUSES)
}

/// Render compile-time string constants as the body of a SQL `IN (...)` list.
/// Only for `const` arrays of plain identifiers — nothing here is escaped.
fn sql_list(items: &[&str]) -> String {
    items
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The `agentic_task_queue` rows (aliased `alias`) in **root** run `r`'s
/// tree: its own root task and every `<run_id>.<n>…` descendant.
///
/// `root_task_id` is indexed and set on every row by the queue's insert
/// trigger (`m20261105_000001_add_task_queue_root_task_id`), so this is a
/// plain equi-join the planner hashes, merges or probes. `r` must be a root
/// (`r.parent_run_id IS NULL`): a child run's id is no row's root. For a run
/// that may be a child, see `lifecycle::crud::boot_cleanup`'s `queue_rows_of_subtree`.
pub(super) fn queue_rows_of_root(alias: &str) -> String {
    format!("{alias}.root_task_id = r.id")
}

/// [`StuckRun::unclaimed_secs`] as a SELECT-list expression over run `r`.
/// `ttl` is the placeholder bound to [`DRIVER_LEASE_TTL_SECS`].
///
/// `queued` is the alias of the run's joined `queued` Global queue rows, for a
/// query that joins them and `GROUP BY r.id`.
///
/// One definition on purpose: every selection that reports the number hands it
/// to the same placement gate (or could), and a clock that ticked differently
/// on two paths would make the gate's answer depend on which loop happened to
/// select the run.
///
/// `GREATEST` skips NULLs, so a run with no lease on record — or, under a LEFT
/// JOIN, no queued row — simply drops that term. The lease term is gated on
/// `driver_id` because a cleanly released lease clears both columns while a
/// dead driver leaves both set. Clamped at 0 so the cast to `u64` cannot wrap.
fn unclaimed_secs_sql(queued: &str, ttl: &str) -> String {
    format!(
        "GREATEST(0, FLOOR(EXTRACT(EPOCH FROM now() - GREATEST( \
             r.updated_at, \
             MAX({queued}.updated_at), \
             CASE WHEN r.driver_id IS NOT NULL \
                  THEN r.driver_heartbeat_at + make_interval(secs => {ttl}) END \
         ))))::bigint AS unclaimed_secs"
    )
}

/// [`StuckRun::available_for_secs`] as a SELECT-list expression over the
/// run's joined `queued` Global rows (`queued`), for a query that `GROUP BY
/// r.id`: seconds since the earliest of them became claimable, negative while
/// it is still ahead. 0 when there is none (a LEFT JOIN that matched nothing).
fn available_for_secs_sql(queued: &str) -> String {
    format!(
        "COALESCE(FLOOR(EXTRACT(EPOCH FROM now() - MIN({queued}.available_at))), 0)::bigint \
         AS available_for_secs"
    )
}

// ── Stranded-run selection ───────────────────────────────────────────────────

/// The `source_type`s the periodic stranded tick ([`find_stuck_runs`]) selects.
///
/// - `workflow`, `airway` — the schedulable, queue-driven kinds it started with.
/// - `analytics` — chat runs and custom-app asks. A root left non-terminal by a
///   dead `oxy serve` replica (a direct drive: a chat the queue admission
///   declined, a cold-resumed answer) used to wait for the `ide`'s one-shot
///   startup pass, and with no `ide` pod nothing ran that. See
///   [`find_stuck_runs`] for what makes selecting one safe from any process.
///
/// Not `builder` (removed with the IDE; its recovery would edit a working copy)
/// and not the one-shot kinds (`compile`, `preagg_cycle`, custom kinds), which
/// live on `queued` Global rows the latency worker already selects.
pub const STRANDED_SOURCE_TYPES: [&str; 3] = ["workflow", "airway", "analytics"];

/// The kinds among [`STRANDED_SOURCE_TYPES`] whose `queued` + `scope_owned`
/// rows shield the run only while **fresh** (younger than the grace).
///
/// Every analytics driver holds the driver lease for the life of its
/// coordinator — the start stamps it at insert, a direct drive and recovery
/// heartbeat it (`lifecycle::driver_lease`) — so once the lease has lapsed no
/// coordinator is alive to claim a scoped row. Such a row is a dead
/// direct-drive's delegation, released by its graceful shutdown or re-queued
/// by the reaper, and nothing but the root's recovery claims it
/// (`claim_task_under_root` adopts the subtree). Shielding it for ever is what
/// would strand a delegating chat. The grace still covers a row a live
/// coordinator just enqueued, as a second guard behind the lease.
pub const LEASE_LIVENESS_SOURCE_TYPES: [&str; 1] = ["analytics"];

/// Find runs that are stranded **and** safe for the periodic global
/// driver loop to pick up — roots of a [`STRANDED_SOURCE_TYPES`] kind.
///
/// "Stranded" means: the driver lease has lapsed, no queue entry is `claimed`
/// (a live worker — the dead case is the reaper's job) **and** no entry is
/// `queued` *and* `scope_owned = true`. The `scope_owned` split is
/// load-bearing:
///
/// - `claimed` (any scope) → a live coordinator owns it → exclude (this is
///   the rung-2 anti-poaching invariant; a live per-request coordinator
///   always has a `claimed`, heart-beating entry, and a live coordinator's
///   transient not-yet-claimed children are `queued scope_owned = true`).
/// - `queued` + `scope_owned = true` → an interactive run's not-yet-claimed
///   task; its live coordinator is about to claim it (the grace window
///   covers the enqueue→start gap) → exclude. For a
///   [`LEASE_LIVENESS_SOURCE_TYPES`] kind only while the row is younger than
///   the grace: past it, with the lease lapsed, the coordinator is gone.
/// - `queued` + `scope_owned = false` → a Global orphan / scheduler-seeded
///   task with **no consumer** in Phase 1 (no standalone unscoped claim
///   worker). This does NOT shield the run — it is exactly the rung-4 /
///   Phase-2 case the periodic driver must pick up and drive.
///
/// The lease is what makes this safe from **any** process, with no premise
/// about who died: every driver of these kinds holds it while alive, so a run
/// a peer drives is never selected. `awaiting_input` is not selected at all:
/// a root parked on a person holds no lease by design, and an answer re-drives
/// it from whichever replica takes it (`agentic_pipeline::queued_answer`, or
/// the answer route's lease-guarded cold resume).
///
/// `get_resumable_root_runs` is still correct for *startup* recovery: a
/// process restart kills every in-flight coordinator, so everything
/// resumable is genuinely orphaned.
///
/// **A lease's TTL counts from when the database last came back**
/// ([`super::availability`]): after an outage every lease has lapsed, on
/// drivers that are alive and could not renew.
///
/// **A paused run is not selected** ([`super::pauses`]): an operator's pause
/// holds what is not yet being driven, here and in
/// [`find_pending_global_runs`], and the run is selected again once it lifts.
///
/// `workspace_id` — when `Some`, only return runs owned by that workspace.
/// `None` returns every workspace's stranded runs. The recovery loop in
/// cloud mode passes the per-iteration workspace_id so it doesn't try to
/// drive workspace-B's run with workspace-A's `PlatformContext`; the
/// startup pass + tests pass `None`.
///
/// **`unclaimed_secs`:** every row also reports how long it has been
/// selectable with nobody taking it (see [`StuckRun::unclaimed_secs`]). It is
/// a column, not a predicate: the selection is the one above, grace window
/// included. The `queued` Global rows it is measured over are LEFT JOINed
/// (a stranded run may have none — `needs_resume` after a crash), on the same
/// keyed match as the `NOT EXISTS`, so the join is a hash over the queued set
/// rather than a test of every (run, row) pair.
pub async fn find_stuck_runs(
    db: &DatabaseConnection,
    grace_secs: u64,
    workspace_id: Option<Uuid>,
) -> Result<Vec<StuckRun>, DbErr> {
    use sea_orm::{DatabaseBackend, FromQueryResult, Statement, Value};

    #[derive(FromQueryResult)]
    struct Row {
        id: String,
        task_status: Option<String>,
        workspace_id: Uuid,
        source_type: Option<String>,
        unclaimed_secs: i64,
        concurrency_key: Option<String>,
        concurrency_max: Option<i32>,
        available_for_secs: i64,
    }

    // The workspace filter is conditional, but every binding must be the
    // same number of placeholders across paths — branch on whether
    // `workspace_id` is set and append the extra clause + value.
    let mut values: Vec<Value> = vec![
        (grace_secs as i32).into(),
        (DRIVER_LEASE_TTL_SECS as i32).into(),
    ];
    let workspace_clause = if let Some(ws) = workspace_id {
        values.push(ws.into());
        " AND r.workspace_id = $3 "
    } else {
        ""
    };
    let held_by_a_live_coordinator = queue_rows_of_root("q");
    let queued_global = queue_rows_of_root("g");
    let unclaimed_secs = unclaimed_secs_sql("g", "$2");
    let available_for_secs = available_for_secs_sql("g");
    let kinds = sql_list(&STRANDED_SOURCE_TYPES);
    let lease_kinds = sql_list(&LEASE_LIVENESS_SOURCE_TYPES);
    let paused = super::pauses::run_is_paused_sql("r");
    // A lease that lapsed while no driver could renew it is not a dead
    // driver's: its TTL counts from when the database last came back
    // (`super::availability`).
    let since = super::availability::available_since_sql();
    // `GROUP BY r.id` alone is enough for the other `r.*` columns: `id` is the
    // table's primary key, so Postgres treats them as functionally dependent.
    let sql = format!(
        "\
        SELECT r.id, r.task_status, r.workspace_id, r.source_type, \
               {unclaimed_secs}, \
               r.concurrency_key, r.concurrency_max, {available_for_secs} \
        FROM agentic_runs r \
        LEFT JOIN agentic_task_queue g \
          ON {queued_global} \
         AND g.queue_status = 'queued' \
         AND g.scope_owned = false \
        WHERE r.source_type IN ({kinds}) \
          AND r.parent_run_id IS NULL \
          AND r.task_status IN ('running', 'delegating', 'waiting_on_child', 'waiting_on_children', 'needs_resume', 'shutdown') \
          AND r.updated_at < now() - make_interval(secs => $1) \
          AND (r.driver_id IS NULL \
               OR r.driver_heartbeat_at IS NULL \
               OR (r.driver_heartbeat_at < now() - make_interval(secs => $2) \
                   AND {since} < now() - make_interval(secs => $2))) \
          {workspace_clause} \
          AND NOT {paused} \
          AND NOT EXISTS ( \
              SELECT 1 FROM agentic_task_queue q \
              WHERE {held_by_a_live_coordinator} \
                AND ( \
                  q.queue_status = 'claimed' \
                  OR (q.queue_status = 'queued' AND q.scope_owned = true \
                      AND (r.source_type NOT IN ({lease_kinds}) \
                           OR q.updated_at >= now() - make_interval(secs => $1))) \
                ) \
          ) \
        GROUP BY r.id"
    );

    let rows = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(db)
    .await?;

    Ok(rows
        .into_iter()
        .map(|r| StuckRun {
            run_id: r.id,
            task_status: r.task_status,
            workspace_id: r.workspace_id,
            source_type: r.source_type,
            // Clamped to 0 in SQL, so the cast cannot wrap.
            unclaimed_secs: r.unclaimed_secs as u64,
            concurrency: ConcurrencyGroup::from_columns(r.concurrency_key, r.concurrency_max),
            available_for_secs: r.available_for_secs,
        })
        .collect())
}

/// Find runs that have a `queued` + `scope_owned = false` queue entry
/// AND are not currently lease-held — the §12 FU4c latency-worker
/// selection. No grace window: a queued row only exists after the seed
/// function fully commits, so there's no mid-commit race to wait out
/// (unlike `find_stuck_runs` which guards against an in-flight worker
/// that's about to enqueue).
///
/// This is intentionally narrower than `find_stuck_runs`: it picks up
/// freshly-seeded Global runs at claim-time (cron / `run-now`) so the
/// periodic loop's grace window doesn't gate them.
///
/// **A paused run is not selected** ([`super::pauses`]). Its `unclaimed_secs`
/// keeps counting while it is held, so once the pause lifts the placement
/// gate sees a run that has waited and lets any process take it.
///
/// **Source-type policy:** this query is type-agnostic on purpose. The
/// "freshly seeded, never claimed" precondition (`queue_status='queued'`
/// + `scope_owned=false`) means no worker has yet executed the spec, so
/// nothing about it needs `find_stuck_runs`' kind list
/// ([`STRANDED_SOURCE_TYPES`]), which names the kinds whose orphans can have
/// no queued Global row at all. Any new top-level
/// source type (analytics agents, future kinds) must be picked up by
/// this latency worker — otherwise scheduled / run-now runs sit
/// `queued` forever. Tests in `latency_worker_picks_up_all_source_types`
/// enforce this contract.
///
/// `workspace_id` — when `Some`, only return pending rows owned by that
/// workspace. When `None`, returns every workspace's pending rows; the
/// caller (e.g. the cloud-mode latency worker) is responsible for
/// grouping by `StuckRun.workspace_id` and routing each row to the
/// correct cached `PlatformContext`.
///
/// **`unclaimed_secs`:** every row also reports how long it has been
/// selectable with nobody taking it (see [`StuckRun::unclaimed_secs`] for the
/// clock). It is a column, not a predicate — the selection is unchanged and
/// still has no grace window.
///
/// **Shape:** an inner join to the run's `queued` Global rows plus `GROUP BY`,
/// not `EXISTS` plus a scalar subquery. The two are the same set (a run is
/// returned iff it has at least one such row, and `MAX` ranges over exactly
/// those rows), but the scalar form re-scanned the queued set once per
/// returned row — 100k buffers where the query had read 280. The join reads
/// it once, and `queue_rows_of_root`'s key lets the planner merge or hash the
/// two sides rather than test every pair. This runs every second on every
/// node; the measurements are in `internal-docs/worker-fleet.md`.
pub async fn find_pending_global_runs(
    db: &DatabaseConnection,
    workspace_id: Option<Uuid>,
) -> Result<Vec<StuckRun>, DbErr> {
    use sea_orm::{DatabaseBackend, FromQueryResult, Statement, Value};

    #[derive(FromQueryResult)]
    struct Row {
        id: String,
        task_status: Option<String>,
        workspace_id: Uuid,
        source_type: Option<String>,
        unclaimed_secs: i64,
        concurrency_key: Option<String>,
        concurrency_max: Option<i32>,
        available_for_secs: i64,
    }

    let mut values: Vec<Value> = vec![(DRIVER_LEASE_TTL_SECS as i32).into()];
    let workspace_clause = if let Some(ws) = workspace_id {
        values.push(ws.into());
        " AND r.workspace_id = $2 "
    } else {
        ""
    };
    let statuses = pending_global_status_sql();
    let queued_global = queue_rows_of_root("q");
    let unclaimed_secs = unclaimed_secs_sql("q", "$1");
    let available_for_secs = available_for_secs_sql("q");
    let paused = super::pauses::run_is_paused_sql("r");
    // As in `find_stuck_runs`: a lease nobody could renew is not a lapsed one.
    let since = super::availability::available_since_sql();
    // `GROUP BY r.id` alone is enough for the other `r.*` columns: `id` is the
    // table's primary key, so Postgres treats them as functionally dependent.
    let sql = format!(
        "\
        SELECT r.id, r.task_status, r.workspace_id, r.source_type, \
               {unclaimed_secs}, \
               r.concurrency_key, r.concurrency_max, {available_for_secs} \
        FROM agentic_runs r \
        JOIN agentic_task_queue q \
          ON {queued_global} \
         AND q.queue_status = 'queued' \
         AND q.scope_owned = false \
        WHERE r.parent_run_id IS NULL \
          AND r.task_status IN ({statuses}) \
          AND (r.driver_id IS NULL \
               OR r.driver_heartbeat_at IS NULL \
               OR (r.driver_heartbeat_at < now() - make_interval(secs => $1) \
                   AND {since} < now() - make_interval(secs => $1))) \
          {workspace_clause} \
          AND NOT {paused} \
        GROUP BY r.id"
    );

    let rows = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| StuckRun {
            run_id: r.id,
            task_status: r.task_status,
            workspace_id: r.workspace_id,
            source_type: r.source_type,
            // Clamped to 0 in SQL, so the cast cannot wrap.
            unclaimed_secs: r.unclaimed_secs as u64,
            concurrency: ConcurrencyGroup::from_columns(r.concurrency_key, r.concurrency_max),
            available_for_secs: r.available_for_secs,
        })
        .collect())
}
