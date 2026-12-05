//! A decision run started and read by an app's own function (`ctx.math`), through the
//! app-core seam (`FunctionProjectContext::{start_decision_run, read_decision_run,
//! read_decision_detail}`).
//!
//! No second path: a start is [`start_run`] with the app as the starter, so a decision the
//! app's build does not list (`oxy-app.json`'s `decisions`) is not found, exactly as the
//! public route answers a caller who may not run it (ruling R4). A read is the poll route's
//! view, of a run of this workspace open to the app (it started it, or listed the decision
//! when it started); any other run reads as not found.

use entity::decision_runs;
use oxy_surface_core::function_seam::{
    DecisionDetailQuery, DecisionLatestRun, DecisionRunEnvironment, DecisionRunError,
    DecisionRunMode, DecisionRunStart,
};
use sea_orm::{
    ColumnTrait, Condition, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, QuerySelect,
};
use serde_json::Value;
use uuid::Uuid;

use super::detail::DetailSink;
use super::payload::{Mode, RequestBudgets, RunEnvironment};
use super::reach::{Coverage, EntityScope};
use super::read;
use super::start::{StartError, StartRequest, Starter, start_run};

/// Queue `start` as its app. Returns the run id.
pub async fn start_for_app(
    apps: &dyn oxy_surface_core::decision_ports::DecisionApps,
    db: &DatabaseConnection,
    start: DecisionRunStart,
) -> Result<Uuid, DecisionRunError> {
    start_run(apps, db, request(start))
        .await
        .map_err(seam_error)
}

/// The app's run `run_id` of `workspace_id`, as the poll route renders it; `None` when there
/// is none or it is another app's.
pub async fn read_for_app(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    app_slug: &str,
    run_id: Uuid,
) -> Result<Option<Value>, DecisionRunError> {
    let failed = |e: sea_orm::DbErr| {
        DecisionRunError::Internal(format!("reading decision run {run_id}: {e}"))
    };
    let Some(run) = read::load_run(db, workspace_id, run_id)
        .await
        .map_err(failed)?
    else {
        return Ok(None);
    };
    if !owns(&read::run_apps(&run), app_slug) {
        return Ok(None);
    }
    let view = read::view(db, &run).await.map_err(failed)?;
    serde_json::to_value(view)
        .map(Some)
        .map_err(|e| DecisionRunError::Internal(format!("encoding decision run {run_id}: {e}")))
}

/// `ctx.math.detail`: the per-entity per-step detail of a run the app may read, as the
/// detail route renders it (`read::read_detail`, the same `limit` clamp and truncation),
/// but unscoped, as `ctx.math.run` is (R35): every entity and every candidate. In a
/// function, reach is the app's to apply (`ctx.user.reach`). `None` when there is no such
/// run in the workspace or it is another app's; the sink is not asked then.
pub async fn detail_for_app(
    db: &DatabaseConnection,
    sink: &dyn DetailSink,
    q: DecisionDetailQuery,
) -> Result<Option<Value>, DecisionRunError> {
    let run_id = q.run_id;
    let failed = |e: sea_orm::DbErr| {
        DecisionRunError::Internal(format!("reading decision run {run_id}: {e}"))
    };
    let Some(run) = read::load_run(db, q.workspace_id, run_id)
        .await
        .map_err(failed)?
    else {
        return Ok(None);
    };
    if !owns(&read::run_apps(&run), &q.app_slug) {
        return Ok(None);
    }
    let filter = read::DetailQuery {
        candidate: q.candidate,
        entity: q.entity,
        field: q.field,
        limit: q.limit,
    };
    let view = read::read_detail(sink, &run, filter, &EntityScope::All, Coverage::Shown)
        .await
        .map_err(|why| {
            DecisionRunError::Internal(format!("reading decision run {run_id}'s detail: {why}"))
        })?;
    serde_json::to_value(view).map(Some).map_err(|e| {
        DecisionRunError::Internal(format!("encoding decision run {run_id}'s detail: {e}"))
    })
}

/// How many runs [`latest_for_app`] reads per page while it looks for one the app may read.
const LATEST_PAGE: u64 = 50;

/// `ctx.math.latestRun`: the newest `done` run of `q`'s decision and mode in its
/// environment that `q`'s app may read (it started it, or listed the decision when it
/// started), as the poll route renders it. Newest by `finished_at`; a run still going,
/// failed, partial or cancelled is passed over. Pages until it finds one, so many runs of
/// another app never hide the app's own.
pub async fn latest_for_app(
    db: &DatabaseConnection,
    q: DecisionLatestRun,
) -> Result<Option<Value>, DecisionRunError> {
    let failed = |e: sea_orm::DbErr| {
        DecisionRunError::Internal(format!("reading the latest `{}` run: {e}", q.decision_name))
    };
    let mut offset = 0;
    loop {
        let page = latest_page(q.clone(), offset)
            .all(db)
            .await
            .map_err(failed)?;
        let done = (page.len() as u64) < LATEST_PAGE;
        if let Some(run) = page
            .into_iter()
            .find(|r| owns(&read::run_apps(r), &q.app_slug))
        {
            let view = read::view(db, &run).await.map_err(failed)?;
            return serde_json::to_value(view).map(Some).map_err(|e| {
                DecisionRunError::Internal(format!("encoding decision run {}: {e}", run.run_id))
            });
        }
        if done {
            return Ok(None);
        }
        offset += LATEST_PAGE;
    }
}

/// One page of `q`'s `done` runs, newest first. A row from before runs recorded their
/// environment is production's, as the run list reads it.
fn latest_page(q: DecisionLatestRun, offset: u64) -> sea_orm::Select<decision_runs::Entity> {
    let environment = match q.environment {
        DecisionRunEnvironment::Production => Condition::any()
            .add(decision_runs::Column::Environment.eq("production"))
            .add(decision_runs::Column::Environment.is_null()),
        DecisionRunEnvironment::Staging => {
            Condition::all().add(decision_runs::Column::Environment.eq("staging"))
        }
    };
    decision_runs::Entity::find()
        .filter(decision_runs::Column::WorkspaceId.eq(q.workspace_id))
        .filter(decision_runs::Column::DecisionName.eq(q.decision_name))
        .filter(decision_runs::Column::Mode.eq(mode_name(q.mode)))
        .filter(decision_runs::Column::Status.eq("done"))
        .filter(environment)
        .order_by_desc(decision_runs::Column::FinishedAt)
        .order_by_desc(decision_runs::Column::RunId)
        .offset(offset)
        .limit(LATEST_PAGE)
}

/// The `decision_runs.mode` a seam mode is stored as.
fn mode_name(mode: DecisionRunMode) -> &'static str {
    match mode {
        DecisionRunMode::Evaluate => Mode::Evaluate.as_str(),
        DecisionRunMode::Optimize => Mode::Optimize.as_str(),
        DecisionRunMode::Backtest => Mode::Backtest.as_str(),
    }
}

/// The public route's request, with the app as the starter.
fn request(s: DecisionRunStart) -> StartRequest {
    StartRequest {
        workspace_id: s.workspace_id,
        org_id: s.org_id,
        decision_name: s.decision_name,
        mode: match s.mode {
            DecisionRunMode::Evaluate => Mode::Evaluate,
            DecisionRunMode::Optimize => Mode::Optimize,
            DecisionRunMode::Backtest => Mode::Backtest,
        },
        candidates: s.candidates,
        budgets: RequestBudgets {
            max_cells: s.budgets.max_cells,
            wall_seconds: s.budgets.wall_seconds,
        },
        environment: match s.environment {
            DecisionRunEnvironment::Production => RunEnvironment::Production,
            DecisionRunEnvironment::Staging => RunEnvironment::Staging,
        },
        keep_detail: s.keep_detail,
        window: s.window,
        parameters: s.parameters,
        hold: s.hold,
        comparison: None,
        series: None,
        starter: Starter::App(s.app_slug),
    }
}

/// A start's refusal in the seam's classes; a missing compile is the retryable one.
pub(super) fn seam_error(e: StartError) -> DecisionRunError {
    match e {
        StartError::BadRequest(m) => DecisionRunError::BadRequest(m),
        StartError::NotFound(m) => DecisionRunError::NotFound(m),
        StartError::TooMany(m) => DecisionRunError::TooMany(m),
        StartError::NotCompiled(m) => DecisionRunError::Retryable(m),
        StartError::Internal(m) => DecisionRunError::Internal(m),
    }
}

/// Whether a run open to `run_apps` (its starter, then the apps that listed it) is
/// `app_slug`'s to read. A run no app listed is no app's.
fn owns(run_apps: &[String], app_slug: &str) -> bool {
    run_apps.iter().any(|a| a == app_slug)
}

#[cfg(test)]
#[path = "from_function_tests.rs"]
mod tests;
