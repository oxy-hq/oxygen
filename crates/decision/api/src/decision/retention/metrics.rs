//! Per-scenario totals (`decision_run_scenario_metrics`) of finished runs past the window.
//!
//! The totals are the resume checkpoint while a run is open (ruling R-a4); once it has
//! finished, the only reader is the search-trace replay (`search_trace`), which answers
//! [`super::super::search_trace::TraceError::Pruned`] after this. The run row and its
//! candidates stay: the poll, the list, `ctx.math.run` / `latestRun`, comparisons and
//! series read those.
//!
//! A large optimize stores up to ~1M rows, so a run is deleted in chunks of
//! [`super::Limits::rows`], and marked `metrics_pruned_at` only once none is left: a pass
//! cut short leaves it unmarked, and the next pass finishes it.

use std::time::Instant;

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement};
use uuid::Uuid;

use super::Limits;
use super::keep::{FINISHED, KEPT_CTE};

/// What one pass removed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MetricsPruned {
    /// Runs whose totals are all gone (and are now marked).
    pub runs: u64,
    /// Rows deleted.
    pub rows: u64,
    /// The pass stopped on its budget with work left.
    pub more: bool,
}

/// Delete the totals of finished runs older than `days`, outside the keep rule
/// ([`KEPT_CTE`]), until none is left or `limits.budget` is spent.
pub async fn prune(
    db: &DatabaseConnection,
    days: u32,
    limits: Limits,
) -> Result<MetricsPruned, DbErr> {
    let days = super::window(days)?;
    let started = Instant::now();
    let mut pruned = MetricsPruned::default();
    loop {
        let runs = pick(db, days, limits.runs).await?;
        if runs.is_empty() {
            return Ok(pruned);
        }
        for run_id in runs {
            if !prune_run(db, run_id, limits, started, &mut pruned).await? {
                // Whether another run is due is the next pass's question.
                pruned.more = true;
                return Ok(pruned);
            }
        }
    }
}

/// Delete one run's totals chunk by chunk, then mark it. `false` once the budget is spent;
/// at least one chunk goes first, so even a spent budget makes progress.
async fn prune_run(
    db: &DatabaseConnection,
    run_id: Uuid,
    limits: Limits,
    started: Instant,
    pruned: &mut MetricsPruned,
) -> Result<bool, DbErr> {
    loop {
        let deleted = delete_chunk(db, run_id, limits.rows).await?;
        pruned.rows += deleted;
        if deleted < limits.rows {
            break;
        }
        if started.elapsed() >= limits.budget {
            return Ok(false);
        }
    }
    mark(db, run_id).await?;
    pruned.runs += 1;
    Ok(started.elapsed() < limits.budget)
}

/// The oldest finished, unmarked runs past the window that nothing keeps.
async fn pick(db: &DatabaseConnection, days: i32, limit: u64) -> Result<Vec<Uuid>, DbErr> {
    let sql = format!(
        "WITH {KEPT_CTE}
         SELECT r.run_id FROM decision_runs r
         WHERE r.status IN {FINISHED}
           AND r.finished_at < now() - make_interval(days => $1)
           AND r.metrics_pruned_at IS NULL
           AND r.run_id NOT IN (SELECT run_id FROM kept)
         ORDER BY r.finished_at, r.run_id
         LIMIT $2"
    );
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            sql,
            [days.into(), (limit as i64).into()],
        ))
        .await?;
    rows.iter()
        .map(|r| r.try_get::<Uuid>("", "run_id"))
        .collect()
}

/// Delete at most `limit` of `run_id`'s rows; how many went.
async fn delete_chunk(db: &DatabaseConnection, run_id: Uuid, limit: u64) -> Result<u64, DbErr> {
    let done = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "DELETE FROM decision_run_scenario_metrics WHERE ctid = ANY(ARRAY(
                 SELECT ctid FROM decision_run_scenario_metrics WHERE run_id = $1 LIMIT $2))",
            [run_id.into(), (limit as i64).into()],
        ))
        .await?;
    Ok(done.rows_affected())
}

async fn mark(db: &DatabaseConnection, run_id: Uuid) -> Result<(), DbErr> {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE decision_runs SET metrics_pruned_at = now() \
         WHERE run_id = $1 AND metrics_pruned_at IS NULL",
        [run_id.into()],
    ))
    .await?;
    Ok(())
}
