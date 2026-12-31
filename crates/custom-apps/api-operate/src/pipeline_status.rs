//! An app pipeline's status reads (`internal-docs/2026-12-24-airconductor-pipelines-design.md`
//! §8.1, phase 3): what an operator needs to see whether a pipeline is
//! healthy, in one app environment.
//!
//! | Route | Answers |
//! | --- | --- |
//! | `GET …/{id}/environments/{name}/pipelines` | `{"environment", "pipelines": [<status>]}`: every pipeline the environment's build declares |
//! | `GET …/{id}/environments/{name}/pipelines/{pipeline}` | one `<status>`; `404 pipeline_not_found` when the build declares no such pipeline |
//!
//! A `<status>` ([`PipelineStatus`]) is the pipeline's live runs and its last
//! ended run (state, start and finish, error, and the latest failed page
//! attempt: code, line, resource, attempt and when), its cron row (next fire), and
//! per declared resource whether a cursor is kept and its size. **Never the
//! cursor**, and nothing else from the app's tenant data: ids, counts, table
//! names, timestamps and the run's capped error (§10).
//!
//! **Who.** A read, so no audit row and no [`RefuseSandboxAgent`]: the
//! console's guard stack, then the environment's scope as every console read
//! that names one (`environment_scope::admit` with the publish-token marker):
//! production for every caller the stack admits; another environment refuses
//! a publish token and needs non-production reach. A sandbox agent token never
//! reaches the handler: the app-grant fence answers it `404`, because
//! `oxy_custom_apps::sandbox_reach::SANDBOX_ALLOWED` does not list these
//! routes. Letting it read its own sandbox would take a row there; `admit`
//! already limits it to that sandbox.
//!
//! [`RefuseSandboxAgent`]: oxy_surface_core::agent_refusal::RefuseSandboxAgent

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::environment_scope;
use crate::pipelines::{Asker, PipelineControls, PipelinePath, PipelineRouteError};

/// One run, as a status read shows it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RunView {
    pub id: Uuid,
    /// `incremental`, `backfill`, `reset` or `rewind`.
    pub kind: String,
    /// `scheduled` or `manual`.
    pub trigger: String,
    /// `queued`, `running`, `succeeded`, `failed` or `superseded`.
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub pages_done: i32,
    pub current_resource: Option<String>,
    /// Cron fires and run requests the run absorbed while it was live.
    pub coalesced_fires: i32,
    /// Rows written per table.
    pub rows_by_table: BTreeMap<String, i64>,
    pub error_code: Option<String>,
    /// At most 300 characters.
    pub error_text: Option<String>,
    /// The latest failed attempt of one of the run's pages, retried or not.
    /// A live run whose page keeps failing shows it here before the run
    /// ends; `error_code` is set only when the run does.
    pub last_page_error: Option<PageErrorView>,
}

/// A run's latest failed page attempt.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PageErrorView {
    /// The page's code, such as `load_failed` or `source_failed`.
    pub code: String,
    /// At most 300 characters, credentials redacted.
    pub message: Option<String>,
    pub resource: Option<String>,
    /// The attempt that failed, from 1.
    pub attempt: Option<i32>,
    pub at: DateTime<Utc>,
}

/// The pipeline's cron row.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleView {
    pub cron: String,
    pub timezone: String,
    pub enabled: bool,
    /// The next fire; `None` while the row is disabled.
    pub next_run_at: Option<DateTime<Utc>>,
    pub last_fired_at: Option<DateTime<Utc>>,
    /// The last fire's failure, cleared by the next fire that succeeds.
    pub last_error: Option<String>,
}

/// A resource's cursor: whether one is kept and its JSON size, never its value.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CursorView {
    pub present: bool,
    pub bytes: u64,
}

/// One declared resource.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceView {
    pub name: String,
    /// `append`, `merge`, `replace`, …
    pub disposition: String,
    pub cursor: CursorView,
    /// Moves on a reset or a rewind.
    pub epoch: i64,
    /// Moves on every save of the resource's state.
    pub version: i64,
    /// The tables the resource has landed; empty before its first page and
    /// after a reset.
    pub tables: Vec<String>,
    /// When its state was last written; `None` before its first page.
    pub updated_at: Option<DateTime<Utc>>,
}

/// One pipeline's status (module docs).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PipelineStatus {
    pub name: String,
    /// The source function, or `builtin:<kind>`; `None` when this release
    /// cannot read the pipeline (`problem`).
    pub source: Option<String>,
    /// Why this release cannot read the pipeline as the build declares it.
    pub problem: Option<String>,
    /// Whether any run of the pipeline is queued or running.
    pub running: bool,
    /// The queued or running runs, oldest first: at most one incremental, one
    /// backfill and one reset or rewind.
    pub live_runs: Vec<RunView>,
    /// The run created last among those that ended, of any kind.
    pub last_run: Option<RunView>,
    /// `None` when the pipeline declares no schedule.
    pub schedule: Option<ScheduleView>,
    /// In the order a run walks them.
    pub resources: Vec<ResourceView>,
}

/// `GET …/pipelines`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PipelinesStatus {
    pub environment: String,
    pub pipelines: Vec<PipelineStatus>,
}

/// The read's doors (module docs), then the root's read.
async fn read(
    controls: &dyn PipelineControls,
    asker: &Asker,
    (id, env): (Uuid, &str),
    pipeline: Option<&str>,
) -> Result<(String, Vec<PipelineStatus>), PipelineRouteError> {
    let db = environment_scope::connect().await?;
    let (app, environment) =
        environment_scope::admit(&db, id, &asker.actor.user, asker.marker.as_ref(), env).await?;
    let pipelines = controls.status(&db, &app, &environment, pipeline).await?;
    Ok((environment.name(), pipelines))
}

/// `GET /customer-apps/{id}/environments/{name}/pipelines`: every pipeline of
/// the environment's build, with its status. An environment whose build
/// declares none answers an empty list.
pub async fn list_pipelines(
    State(controls): State<Arc<dyn PipelineControls>>,
    asker: Asker,
    Path((id, env)): Path<(Uuid, String)>,
) -> Result<Json<PipelinesStatus>, PipelineRouteError> {
    let (environment, pipelines) = read(controls.as_ref(), &asker, (id, &env), None).await?;
    Ok(Json(PipelinesStatus {
        environment,
        pipelines,
    }))
}

/// `GET /customer-apps/{id}/environments/{name}/pipelines/{pipeline}`: one
/// pipeline's status.
pub async fn get_pipeline(
    State(controls): State<Arc<dyn PipelineControls>>,
    asker: Asker,
    Path((id, env, pipeline)): PipelinePath,
) -> Result<Json<PipelineStatus>, PipelineRouteError> {
    let (_, pipelines) = read(controls.as_ref(), &asker, (id, &env), Some(&pipeline)).await?;
    pipelines.into_iter().next().map(Json).ok_or_else(|| {
        crate::pipelines::ControlRefusal::new(
            axum::http::StatusCode::NOT_FOUND,
            "pipeline_not_found",
            format!("the {env} environment's build declares no pipeline {pipeline:?}"),
        )
        .into()
    })
}

#[cfg(test)]
#[path = "pipeline_status_tests.rs"]
mod tests;
