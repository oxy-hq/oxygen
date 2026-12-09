//! A finished run's detail (`oxy_decision.run_detail` in the workspace's Airhouse) past the
//! window.
//!
//! Detail is read by the detail route and `ctx.math.detail`, through the run. Besides the
//! keep rule every prune shares ([`super::keep::KEPT_CTE`]), a run an experiment's design
//! froze its suggestion from keeps its detail: the experiment's report links back to it.
//! Which runs those are is the experiments domain's answer
//! ([`DecisionExperiments`]); without it nothing in that workspace is pruned.
//!
//! Per workspace, a batch: one Airhouse `DELETE` for the runs that may have rows there, then
//! the batch is marked (`detail_pruned_at`, and `detail_status` reads `unavailable: pruned
//! after N days`). A `failed:` write may have stopped after some chunks landed, and a run that
//! asked for detail but has no status may have died mid-write, so both get the delete
//! ([`MAY_HAVE_ROWS`]). A failed delete marks nothing, so the next pass retries it; a run that
//! wrote nothing (`unavailable:`, or no detail asked) is only marked, its status unchanged.
//! A workspace with no Airhouse tenant has nothing to delete; a process with Airhouse turned
//! off deletes nothing and marks nothing
//! ([`AIRHOUSE_OFF_HERE`](crate::decision::detail_airhouse::AIRHOUSE_OFF_HERE) is a failed
//! delete), leaving the run to a process that has it. On a deployment without Airhouse no run
//! wrote or failed a write, so its batches send no delete and are simply marked.

use std::collections::HashSet;
use std::time::Instant;

use oxy_surface_core::decision_ports::DecisionExperiments;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement};
use uuid::Uuid;

use super::Limits;
use super::keep::{FINISHED, KEPT_CTE};
use crate::decision::detail::{DetailSink, DetailStatus};
use crate::decision::detail_airhouse::NO_AIRHOUSE;

/// Whether a run may have detail rows in Airhouse, over `decision_runs` columns. A write
/// records `written:`, or `failed:` when it stopped (perhaps after some chunks landed). No
/// status means the run asked for none (`close` writes detail only when the request's
/// `detail` is set; the detail a window or backtest forces stays in memory), or it asked and
/// died before recording how the write went. `unavailable:` means nothing was written.
/// Never NULL: a NULL status makes each `LIKE` NULL, so the whole is wrapped in `COALESCE`.
const MAY_HAVE_ROWS: &str = "COALESCE(detail_status LIKE 'written%' OR detail_status LIKE 'failed%' \
     OR (detail_status IS NULL AND request->>'detail' = 'true'), false)";

/// What one pass removed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DetailPruned {
    /// Runs marked pruned.
    pub runs: u64,
    /// Of those, runs whose Airhouse rows a delete was sent for.
    pub deleted: u64,
    /// The pass stopped on its budget with work left.
    pub more: bool,
}

/// The `detail_status` of a pruned run that may have written detail.
pub fn pruned_status(days: u32) -> String {
    DetailStatus::Unavailable(format!("pruned after {days} days")).as_column()
}

/// Delete the detail of finished runs older than `days` that nothing keeps, workspace by
/// workspace, until none is left or `limits.budget` is spent.
pub async fn prune(
    db: &DatabaseConnection,
    sink: &dyn DetailSink,
    experiments: &dyn DecisionExperiments,
    days: u32,
    limits: Limits,
) -> Result<DetailPruned, DbErr> {
    let pass = Pass {
        db,
        sink,
        window: super::window(days)?,
        status: pruned_status(days),
        limits,
        started: Instant::now(),
    };
    let mut pruned = DetailPruned::default();
    for workspace_id in workspaces(db, pass.window).await? {
        let Some(frozen) = frozen_runs(db, experiments, workspace_id).await else {
            continue;
        };
        if !pass.workspace(workspace_id, &frozen, &mut pruned).await? {
            pruned.more = true;
            return Ok(pruned);
        }
    }
    Ok(pruned)
}

/// The runs `workspace_id`'s experiments froze, or `None` (logged) when the experiments
/// domain cannot say: then nothing in the workspace is pruned.
async fn frozen_runs(
    db: &DatabaseConnection,
    experiments: &dyn DecisionExperiments,
    workspace_id: Uuid,
) -> Option<HashSet<Uuid>> {
    match experiments.frozen_runs(db, workspace_id).await {
        Ok(frozen) => Some(frozen),
        Err(why) => {
            tracing::warn!(%workspace_id, error = %why,
                "decision retention: no answer from experiments; keeping this workspace's detail");
            None
        }
    }
}

/// One detail pass: what every workspace's batches share.
struct Pass<'a> {
    db: &'a DatabaseConnection,
    sink: &'a dyn DetailSink,
    window: i32,
    status: String,
    limits: Limits,
    started: Instant,
}

impl Pass<'_> {
    /// Prune `workspace_id` batch by batch. `false` once the budget is spent.
    async fn workspace(
        &self,
        workspace_id: Uuid,
        frozen: &HashSet<Uuid>,
        pruned: &mut DetailPruned,
    ) -> Result<bool, DbErr> {
        loop {
            let batch = pick(self.db, workspace_id, self.window, frozen, self.limits.runs).await?;
            if batch.is_empty() {
                return Ok(true);
            }
            // A failed delete marks nothing: the next pass retries the batch.
            let Some(deleted) = self.delete_rows(workspace_id, &batch).await else {
                return Ok(true);
            };
            let ids: Vec<Uuid> = batch.iter().map(|(id, _)| *id).collect();
            mark(self.db, &ids, &self.status).await?;
            pruned.runs += ids.len() as u64;
            pruned.deleted += deleted;
            if self.started.elapsed() >= self.limits.budget {
                return Ok(false);
            }
            if (batch.len() as u64) < self.limits.runs {
                return Ok(true);
            }
        }
    }

    /// Delete from Airhouse the detail of the batch's runs that may have rows there: how
    /// many, or `None` (logged) when the delete failed. A workspace with no Airhouse tenant
    /// has nothing left to delete.
    async fn delete_rows(&self, workspace_id: Uuid, batch: &[(Uuid, bool)]) -> Option<u64> {
        let written: Vec<Uuid> = (batch.iter())
            .filter(|(_, may_have_rows)| *may_have_rows)
            .map(|(id, _)| *id)
            .collect();
        if written.is_empty() {
            return Some(0);
        }
        match self.sink.delete(workspace_id, &written).await {
            Ok(()) => Some(written.len() as u64),
            Err(why) if why == NO_AIRHOUSE => Some(written.len() as u64),
            Err(why) => {
                tracing::warn!(%workspace_id, error = %why,
                    "decision retention: detail delete failed; retried next pass");
                None
            }
        }
    }
}

/// Workspaces with a finished run past the window whose detail is not yet pruned, the one
/// waiting longest first.
async fn workspaces(db: &DatabaseConnection, days: i32) -> Result<Vec<Uuid>, DbErr> {
    let sql = format!(
        "WITH {KEPT_CTE}
         SELECT r.workspace_id FROM decision_runs r
         WHERE r.status IN {FINISHED}
           AND r.finished_at < now() - make_interval(days => $1)
           AND r.detail_pruned_at IS NULL
           AND r.run_id NOT IN (SELECT run_id FROM kept)
         GROUP BY r.workspace_id
         ORDER BY min(r.finished_at)"
    );
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            sql,
            [days.into()],
        ))
        .await?;
    rows.iter()
        .map(|r| r.try_get::<Uuid>("", "workspace_id"))
        .collect()
}

/// The oldest prunable runs of `workspace_id`, and whether each may have detail rows.
async fn pick(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    days: i32,
    frozen: &HashSet<Uuid>,
    limit: u64,
) -> Result<Vec<(Uuid, bool)>, DbErr> {
    let frozen: Vec<String> = frozen.iter().map(Uuid::to_string).collect();
    let sql = format!(
        "WITH {KEPT_CTE}
         SELECT r.run_id, {MAY_HAVE_ROWS} AS may_have_rows
         FROM decision_runs r
         WHERE r.workspace_id = $1
           AND r.status IN {FINISHED}
           AND r.finished_at < now() - make_interval(days => $2)
           AND r.detail_pruned_at IS NULL
           AND r.run_id NOT IN (SELECT run_id FROM kept)
           AND NOT jsonb_exists($3::jsonb, r.run_id::text)
         ORDER BY r.finished_at, r.run_id
         LIMIT $4"
    );
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            sql,
            [
                workspace_id.into(),
                days.into(),
                serde_json::json!(frozen).into(),
                (limit as i64).into(),
            ],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok((
                r.try_get::<Uuid>("", "run_id")?,
                r.try_get::<bool>("", "may_have_rows")?,
            ))
        })
        .collect()
}

async fn mark(db: &DatabaseConnection, ids: &[Uuid], status: &str) -> Result<(), DbErr> {
    let ids: Vec<String> = ids.iter().map(Uuid::to_string).collect();
    let sql = format!(
        "UPDATE decision_runs SET detail_pruned_at = now(),
             detail_status = CASE WHEN {MAY_HAVE_ROWS} THEN $2 ELSE detail_status END
         WHERE run_id IN (SELECT jsonb_array_elements_text($1::jsonb)::uuid)
           AND detail_pruned_at IS NULL"
    );
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        [serde_json::json!(ids).into(), status.into()],
    ))
    .await?;
    Ok(())
}
