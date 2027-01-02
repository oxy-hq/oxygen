//! An app pipeline's control routes (`internal-docs/2026-12-24-airconductor-pipelines-design.md`
//! §8.1, phases 2d and 3): run, reset, rewind and backfill, in one app
//! environment. The status reads are [`crate::pipeline_status`]'s.
//!
//! | Route | Body | What it does |
//! | --- | --- | --- |
//! | `POST …/{id}/environments/{name}/pipelines/{pipeline}/run` | none | starts an incremental run and queues its first page, or joins the live one |
//! | `POST …/{id}/environments/{name}/pipelines/{pipeline}/reset` | `{"confirm": "<pipeline>"}` | queues a reset: every table dropped, every resource's state cleared, the epochs raised |
//! | `POST …/rewind` | `{"resources"?: [..], "to": {"cursor": <json>}, "force"?: bool}` | queues a rewind of the named resources (every one when absent); `"cursor": null` clears it |
//! | `POST …/backfill` | `{"from", "to", "period", "resources"?}` | refused for now (below) |
//! | `GET …/{pipeline}/tables` | query | what the pipeline landed in Airhouse ([`crate::pipeline_tables`]) |
//!
//! **Paths.** The note puts these under `/api/apps/{app_id}/envs/{env}/pipelines`.
//! No such mount exists; the console's `/customer-apps/{id}/environments/{name}`
//! nest does, with the app-admin guard stack in front, so they live there.
//!
//! **Who.** The console's guard stack (app admin or staff), then
//! [`RefuseSandboxAgent`] and no publish token: a reset deletes data, and
//! neither credential is a person asking for that. Outside production the
//! caller must be able to open the app's non-production environments, as
//! every console route that names one (`environment_scope`).
//!
//! **Run** starts what a cron fire starts (`pipeline_schedule::fire`): an
//! incremental run and its first page, in one transaction, with the resources
//! and the source function of the build the environment serves, so a
//! pipeline with no schedule runs too. It is single-flight: when an
//! incremental run is already queued or running, nothing is started and the
//! route answers `200` with that run's id and `"joined": true` (§5.6: the
//! request is recorded on the live run, as a coalesced fire is); a new run is
//! `202` with `"joined": false`. While a reset or rewind is queued or running
//! it is refused, `409 control_in_progress`: that control would supersede the
//! new run before its first page. Audited as `app.pipeline_run`.
//!
//! **What happens.** The route validates and answers `202` with the request's
//! run id; the work runs as a `pipeline_control` task in the pipeline's
//! concurrency group, so no page is in flight when it does. A second reset or
//! rewind while one is queued or running is `409 control_in_progress`. Each
//! accepted request writes one audit row (`app.pipeline_reset`,
//! `app.pipeline_rewind`): actor, app, environment, pipeline and the request.
//! The tables a reset drops are known only when it runs: the run row keeps
//! them (`rows_by_table`).
//!
//! **Backfill** is refused with `replace_backfill_unsupported` (409) when a
//! named resource is a `replace` resource (it needs a per-chunk window swap,
//! which Airway does not have), and otherwise with `backfill_not_supported`
//! (501): the page contract gives a source no window yet (phase 3), and the
//! page executor refuses a chunk page. Nothing is queued either way.
//!
//! The decisions that need the build and the state rows are the root's
//! ([`PipelineControls`]); this crate keeps the HTTP shape, the doors and the
//! audit row.

use std::sync::Arc;

use async_trait::async_trait;
use axum::Json;
use axum::extract::{FromRequestParts, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use entity::apps;
use oxy_authn::types::AppPublishTokenAuth;
use oxy_surface_core::agent_refusal::RefuseSandboxAgent;
use oxy_surface_core::audit::{self, AuditEntry, RequestActor};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::environment_scope::{self, ScopeError};

/// The audit action of an accepted reset.
pub const PIPELINE_RESET: &str = "app.pipeline_reset";
/// The audit action of an accepted rewind.
pub const PIPELINE_REWIND: &str = "app.pipeline_rewind";
/// The audit action of an accepted run request, new or joined.
pub const PIPELINE_RUN: &str = "app.pipeline_run";

/// `POST …/reset`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResetBody {
    /// The pipeline's name, typed again: a reset deletes the tables.
    pub confirm: String,
}

/// `POST …/rewind`'s `to`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RewindTo {
    /// The cursor to set; JSON `null` clears it. A date (`{"date"}`) needs
    /// the source's `cursorAt` hook (phase 3), so only a cursor is taken.
    pub cursor: serde_json::Value,
}

/// `POST …/rewind`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RewindBody {
    #[serde(default)]
    pub resources: Option<Vec<String>>,
    pub to: RewindTo,
    /// Rewind a resource whose tables would duplicate rows on a re-pull.
    #[serde(default)]
    pub force: bool,
}

/// `POST …/backfill`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackfillBody {
    pub from: String,
    pub to: String,
    pub period: String,
    #[serde(default)]
    pub resources: Option<Vec<String>>,
}

/// What a control route asks of the root, validated for shape.
#[derive(Debug, Clone, PartialEq)]
pub enum ControlAsk {
    Reset,
    Rewind {
        /// Empty: every declared resource.
        resources: Vec<String>,
        cursor: Option<serde_json::Value>,
        force: bool,
    },
    Backfill {
        resources: Vec<String>,
    },
}

/// A refusal with its code (`{"error","message"}`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlRefusal {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl ControlRefusal {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }
}

/// What the root queued.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ControlAccepted {
    /// The `pipeline_runs` row of the request.
    pub run_id: Uuid,
    pub kind: &'static str,
    pub pipeline: String,
    pub environment: String,
}

/// What the root did with a run request.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RunAccepted {
    /// The new run, or the live run the request joined.
    pub run_id: Uuid,
    /// Always `incremental`.
    pub kind: &'static str,
    pub pipeline: String,
    pub environment: String,
    /// `true`: an incremental run was already queued or running, and no
    /// second one was started.
    pub joined: bool,
}

/// The root's side of a pipeline route: resolve the pipeline from the build
/// `environment` serves, check the request against it and its state, and
/// queue the task, or read its status. Set by `oxy-server`.
#[async_trait]
pub trait PipelineControls: Send + Sync {
    async fn ask(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        environment: &AppEnvironment,
        pipeline: &str,
        ask: ControlAsk,
    ) -> Result<ControlAccepted, ControlRefusal>;

    /// Start an incremental run of `pipeline`, or join the live one (module
    /// docs).
    async fn run(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        environment: &AppEnvironment,
        pipeline: &str,
    ) -> Result<RunAccepted, ControlRefusal>;

    /// Every pipeline the environment's build declares, or only `pipeline`
    /// (`404 pipeline_not_found` when it declares no such pipeline).
    async fn status(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        environment: &AppEnvironment,
        pipeline: Option<&str>,
    ) -> Result<Vec<crate::pipeline_status::PipelineStatus>, ControlRefusal>;

    /// What `pipeline`'s resources landed in the environment's Airhouse
    /// schema: counts, duplicate keys and, when asked, a page of key values
    /// (`crate::pipeline_tables`). Read-only; `404 pipeline_not_found`,
    /// `400 unknown_resource`, `503` when Airhouse cannot be read.
    async fn tables(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        environment: &AppEnvironment,
        pipeline: &str,
        ask: crate::pipeline_tables::TablesAsk,
    ) -> Result<crate::pipeline_tables::PipelineTables, ControlRefusal>;
}

/// A control route's error.
#[derive(Debug)]
pub enum PipelineRouteError {
    Scope(ScopeError),
    Refused(ControlRefusal),
}

impl From<ScopeError> for PipelineRouteError {
    fn from(e: ScopeError) -> Self {
        Self::Scope(e)
    }
}

impl From<ControlRefusal> for PipelineRouteError {
    fn from(e: ControlRefusal) -> Self {
        Self::Refused(e)
    }
}

impl IntoResponse for PipelineRouteError {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::Scope(e) => (e.status, e.code, e.message),
            Self::Refused(e) => (e.status, e.code, e.message),
        };
        (status, Json(json!({ "error": code, "message": message }))).into_response()
    }
}

/// The request's path: app, environment, pipeline.
pub(crate) type PipelinePath = Path<(Uuid, String, String)>;

/// Who asks, as every pipeline route takes it.
pub struct Asker {
    pub(crate) actor: RequestActor,
    pub(crate) marker: Option<AppPublishTokenAuth>,
}

/// Who asks, read from the request's parts: the actor (401 without one) and
/// the publish-token marker, if a publish token authenticated it.
impl<S: Send + Sync> FromRequestParts<S> for Asker {
    type Rejection = StatusCode;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        let actor = RequestActor::from_request_parts(parts, state).await?;
        let marker = parts.extensions.get::<AppPublishTokenAuth>().cloned();
        Ok(Self { actor, marker })
    }
}

/// The routes (pipelines design §8.1): the status reads, then run, reset,
/// rewind and backfill, each of which queues a task in the pipeline's group,
/// or refuses. Postgres and the queue — FleetOk. Then the read of what the
/// pipeline landed (`crate::pipeline_tables`): Postgres and the workspace's
/// Airhouse, read-only.
pub fn routes() -> axum::Router<crate::OperateState> {
    axum::Router::new()
        .route(
            "/{id}/environments/{name}/pipelines",
            axum::routing::get(crate::pipeline_status::list_pipelines),
        )
        .route(
            "/{id}/environments/{name}/pipelines/{pipeline}",
            axum::routing::get(crate::pipeline_status::get_pipeline),
        )
        .route(
            "/{id}/environments/{name}/pipelines/{pipeline}/tables",
            axum::routing::get(crate::pipeline_tables::get_pipeline_tables),
        )
        .route(
            "/{id}/environments/{name}/pipelines/{pipeline}/run",
            axum::routing::post(run_pipeline),
        )
        .route(
            "/{id}/environments/{name}/pipelines/{pipeline}/reset",
            axum::routing::post(reset_pipeline),
        )
        .route(
            "/{id}/environments/{name}/pipelines/{pipeline}/rewind",
            axum::routing::post(rewind_pipeline),
        )
        .route(
            "/{id}/environments/{name}/pipelines/{pipeline}/backfill",
            axum::routing::post(backfill_pipeline),
        )
}

/// `POST /customer-apps/{id}/environments/{name}/pipelines/{pipeline}/run`:
/// start an incremental run, or join the live one (module docs). No body.
pub async fn run_pipeline(
    _refuse: RefuseSandboxAgent,
    State(controls): State<Arc<dyn PipelineControls>>,
    asker: Asker,
    Path((id, env, pipeline)): PipelinePath,
) -> Result<(StatusCode, Json<RunAccepted>), PipelineRouteError> {
    let (db, app, environment) = admit_writer(&asker, id, &env).await?;
    let accepted = controls.run(&db, &app, &environment, &pipeline).await?;
    let note = json!({ "action": "run", "joined": accepted.joined });
    let audited = Audited {
        action: PIPELINE_RUN,
        pipeline: &pipeline,
        run_id: accepted.run_id,
        request: note,
    };
    audit_accepted(&db, &asker, (&app, &environment), audited).await;
    let status = if accepted.joined {
        StatusCode::OK
    } else {
        StatusCode::ACCEPTED
    };
    Ok((status, Json(accepted)))
}

/// `POST /customer-apps/{id}/environments/{name}/pipelines/{pipeline}/reset`:
/// queue a reset of the pipeline in that environment (module docs). The body
/// must name the pipeline again.
pub async fn reset_pipeline(
    _refuse: RefuseSandboxAgent,
    State(controls): State<Arc<dyn PipelineControls>>,
    asker: Asker,
    Path((id, env, pipeline)): PipelinePath,
    Json(body): Json<ResetBody>,
) -> Result<(StatusCode, Json<ControlAccepted>), PipelineRouteError> {
    if body.confirm != pipeline {
        return Err(ControlRefusal::new(
            StatusCode::BAD_REQUEST,
            "confirm_mismatch",
            "a reset drops every table of the pipeline: set `confirm` to the pipeline's name",
        )
        .into());
    }
    let target = (id, env.as_str(), pipeline.as_str());
    ask(controls.as_ref(), &asker, target, ControlAsk::Reset).await
}

/// `POST /customer-apps/{id}/environments/{name}/pipelines/{pipeline}/rewind`:
/// queue a rewind of the named resources (module docs). Refused when a
/// table would duplicate rows on a re-pull, unless `force`.
pub async fn rewind_pipeline(
    _refuse: RefuseSandboxAgent,
    State(controls): State<Arc<dyn PipelineControls>>,
    asker: Asker,
    Path((id, env, pipeline)): PipelinePath,
    Json(body): Json<RewindBody>,
) -> Result<(StatusCode, Json<ControlAccepted>), PipelineRouteError> {
    let asked = ControlAsk::Rewind {
        resources: body.resources.unwrap_or_default(),
        cursor: Some(body.to.cursor).filter(|c| !c.is_null()),
        force: body.force,
    };
    let target = (id, env.as_str(), pipeline.as_str());
    ask(controls.as_ref(), &asker, target, asked).await
}

/// `POST /customer-apps/{id}/environments/{name}/pipelines/{pipeline}/backfill`:
/// refused until backfill runs (module docs), after the same doors.
pub async fn backfill_pipeline(
    _refuse: RefuseSandboxAgent,
    State(controls): State<Arc<dyn PipelineControls>>,
    asker: Asker,
    Path((id, env, pipeline)): PipelinePath,
    Json(body): Json<BackfillBody>,
) -> Result<(StatusCode, Json<ControlAccepted>), PipelineRouteError> {
    let asked = ControlAsk::Backfill {
        resources: body.resources.unwrap_or_default(),
    };
    let target = (id, env.as_str(), pipeline.as_str());
    ask(controls.as_ref(), &asker, target, asked).await
}

/// The writes' doors: no publish token, then the environment's scope.
async fn admit_writer(
    asker: &Asker,
    id: Uuid,
    env: &str,
) -> Result<(DatabaseConnection, apps::Model, AppEnvironment), PipelineRouteError> {
    if asker.marker.is_some() {
        return Err(ScopeError::publish_token_refused(env).into());
    }
    let db = environment_scope::connect().await?;
    let (app, environment) =
        environment_scope::admit(&db, id, &asker.actor.user, None, env).await?;
    Ok((db, app, environment))
}

/// What one accepted request's audit row says.
struct Audited<'a> {
    action: &'static str,
    pipeline: &'a str,
    run_id: Uuid,
    request: serde_json::Value,
}

async fn audit_accepted(
    db: &DatabaseConnection,
    asker: &Asker,
    (app, environment): (&apps::Model, &AppEnvironment),
    audited: Audited<'_>,
) {
    audit::record_best_effort(
        db,
        AuditEntry::for_request(&asker.actor, audited.action)
            .org(app.org_id)
            .target("app", app.id.to_string(), app.slug.clone())
            .environment(environment.name())
            .metadata(json!({
                "pipeline": audited.pipeline,
                "run_id": audited.run_id,
                "request": audited.request,
            })),
    )
    .await;
}

/// The doors, the root's decision, then the audit row.
async fn ask(
    controls: &dyn PipelineControls,
    asker: &Asker,
    (id, env, pipeline): (Uuid, &str, &str),
    asked: ControlAsk,
) -> Result<(StatusCode, Json<ControlAccepted>), PipelineRouteError> {
    let (db, app, environment) = admit_writer(asker, id, env).await?;
    let accepted = controls
        .ask(&db, &app, &environment, pipeline, asked.clone())
        .await?;
    let action = match asked {
        ControlAsk::Reset => PIPELINE_RESET,
        ControlAsk::Rewind { .. } | ControlAsk::Backfill { .. } => PIPELINE_REWIND,
    };
    let audited = Audited {
        action,
        pipeline,
        run_id: accepted.run_id,
        request: request_note(&asked),
    };
    audit_accepted(&db, asker, (&app, &environment), audited).await;
    Ok((StatusCode::ACCEPTED, Json(accepted)))
}

/// What the audit row says was asked: names and flags, never a cursor (a
/// cursor is the source's, and may hold anything).
fn request_note(asked: &ControlAsk) -> serde_json::Value {
    match asked {
        ControlAsk::Reset => json!({ "action": "reset" }),
        ControlAsk::Rewind {
            resources,
            cursor,
            force,
        } => json!({
            "action": "rewind",
            "resources": resources,
            "clears_cursor": cursor.is_none(),
            "force": force,
        }),
        ControlAsk::Backfill { resources } => {
            json!({ "action": "backfill", "resources": resources })
        }
    }
}

#[cfg(test)]
#[path = "pipelines_tests.rs"]
mod tests;
