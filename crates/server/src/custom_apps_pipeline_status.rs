//! The root's side of an app pipeline's status reads
//! (`oxy_api_custom_apps_operate::pipeline_status`; pipelines design §8.1,
//! phase 3): every pipeline the build an environment serves declares
//! (`served_pipelines`), each with its runs and cron row
//! (`agentic_runtime::pipeline_status_store`) and its resources' state rows
//! (`agentic_airway::pages::status`), which give a cursor's size and never
//! its value.
//!
//! An environment that serves no build declares no pipeline: the list is
//! empty, and one pipeline is not found.

use agentic_airway::pages::key::PipelineRef;
use agentic_airway::pages::status::{ResourceSummary, resource_summaries};
use agentic_core::pipeline_manifest::PipelineSpec;
use agentic_runtime::entity::schedule;
use agentic_runtime::pipeline_schedule::PipelineScheduleRef;
use agentic_runtime::pipeline_status_store::{RunSummary, pipeline_runs, schedule_row};
use axum::http::StatusCode;
use entity::apps;
use oxy_api_custom_apps_functions::pipeline_source::{ResolveError, served_pipelines};
use oxy_api_custom_apps_operate::pipeline_status::{
    CursorView, PageErrorView, PipelineStatus, ResourceView, RunView, ScheduleView,
};
use oxy_api_custom_apps_operate::pipelines::ControlRefusal;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

/// The status of every pipeline of `app` in `environment`, or of `only`.
pub(crate) async fn status(
    db: &DatabaseConnection,
    app: &apps::Model,
    environment: &AppEnvironment,
    only: Option<&str>,
) -> Result<Vec<PipelineStatus>, ControlRefusal> {
    let env = environment.name();
    let served = match served_pipelines(db, app.id, &env).await {
        Ok(served) => served,
        Err(ResolveError::Gone(_)) => return Ok(Vec::new()),
        Err(ResolveError::Transient(why)) => {
            tracing::warn!(target: "pipelines", app_id = %app.id, "status: {why}");
            return Err(ControlRefusal::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "pipeline_lookup_failed",
                "the pipelines could not be read; retry shortly",
            ));
        }
    };
    let scope = Scope {
        app_id: app.id,
        workspace_id: served.workspace_id,
        environment,
        env: &env,
    };
    let mut out = Vec::new();
    for (name, spec) in &served.pipelines {
        if only.is_some_and(|p| p != name) {
            continue;
        }
        let one = pipeline_status(db, &scope, name, spec.as_ref())
            .await
            .map_err(|e| {
                tracing::error!(target: "pipelines", app_id = %app.id, error = %e, "status read failed");
                ControlRefusal::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "state_read_failed",
                    "the pipeline's state could not be read; retry shortly",
                )
            })?;
        out.push(one);
    }
    Ok(out)
}

/// Where the pipelines live.
struct Scope<'a> {
    app_id: Uuid,
    workspace_id: Uuid,
    environment: &'a AppEnvironment,
    env: &'a str,
}

async fn pipeline_status(
    db: &DatabaseConnection,
    scope: &Scope<'_>,
    name: &str,
    spec: Result<&PipelineSpec, &String>,
) -> Result<PipelineStatus, DbErr> {
    let runs = pipeline_runs(db, (scope.app_id, scope.env, name)).await?;
    let app_id = scope.app_id.to_string();
    let target = PipelineScheduleRef {
        app_id: &app_id,
        environment: match scope.environment {
            AppEnvironment::Production => None,
            _ => Some(scope.env),
        },
        pipeline: name,
    };
    let schedule = schedule_row(db, scope.workspace_id, target).await?;
    let pref = PipelineRef::new(scope.app_id, scope.env, name);
    let rows = resource_summaries(db, scope.workspace_id, &pref).await?;
    let (source, problem, resources) = match spec {
        Ok(spec) => (Some(spec.source.clone()), None, resource_views(spec, &rows)),
        Err(why) => (None, Some(why.clone()), Vec::new()),
    };
    Ok(PipelineStatus {
        name: name.to_string(),
        source,
        problem,
        running: !runs.live.is_empty(),
        live_runs: runs.live.into_iter().map(run_view).collect(),
        last_run: runs.last.map(run_view),
        schedule: schedule.map(schedule_view),
        resources,
    })
}

/// Each declared resource, in run order, beside its state row if it has one.
fn resource_views(
    spec: &PipelineSpec,
    rows: &std::collections::BTreeMap<String, ResourceSummary>,
) -> Vec<ResourceView> {
    spec.resource_order()
        .into_iter()
        .map(|name| {
            let disposition = spec
                .resources
                .get(name)
                .map(|r| r.disposition.as_str().to_string())
                .unwrap_or_default();
            let row = rows.get(name);
            ResourceView {
                name: name.to_string(),
                disposition,
                cursor: CursorView {
                    present: row.is_some_and(|r| r.cursor_bytes.is_some()),
                    bytes: row.and_then(|r| r.cursor_bytes).unwrap_or(0),
                },
                epoch: row.map_or(0, |r| r.epoch),
                version: row.map_or(0, |r| r.version),
                tables: row.map(|r| r.tables.clone()).unwrap_or_default(),
                updated_at: row.map(|r| r.updated_at),
            }
        })
        .collect()
}

fn run_view(run: RunSummary) -> RunView {
    RunView {
        id: run.id,
        kind: run.kind,
        trigger: run.trigger,
        status: run.status,
        created_at: run.created_at,
        started_at: run.started_at,
        finished_at: run.finished_at,
        pages_done: run.pages_done,
        current_resource: run.current_resource,
        coalesced_fires: run.coalesced_fires,
        rows_by_table: run.rows_by_table,
        error_code: run.error_code,
        error_text: run.error_text,
        last_page_error: run.last_page_error.map(|e| PageErrorView {
            code: e.code,
            message: e.text,
            resource: e.resource,
            attempt: e.attempt,
            at: e.at,
        }),
    }
}

fn schedule_view(row: schedule::Model) -> ScheduleView {
    ScheduleView {
        cron: row.cron_expr,
        timezone: row.timezone,
        enabled: row.enabled,
        next_run_at: row.enabled.then(|| row.next_run_at.to_utc()),
        last_fired_at: row.last_fired_at.map(|t| t.to_utc()),
        last_error: row.last_error,
    }
}

#[cfg(test)]
#[path = "custom_apps_pipeline_status_tests.rs"]
mod tests;
