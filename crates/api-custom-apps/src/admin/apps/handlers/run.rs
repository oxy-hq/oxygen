//! `POST /admin/apps/{id}/functions/{name}/runs`: a one-off function run.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use entity::prelude::AppFunctions;
use entity::{app_functions, apps};
use oxy_custom_apps_runtime::function_runs::FunctionRuns;
use oxy_custom_apps_runtime::function_trigger::{Asked, FunctionJobTrigger};
use oxy_platform::db::establish_connection;
use oxy_surface_core::app_lifecycle::AppLifecycle;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use std::sync::Arc;
use uuid::Uuid;

use crate::admin::apps::dto::*;
use crate::admin::apps::environment_scope::RunFunctionJobResponse;

// `pub`: the extracted `oxy-api-partner-console` surface publishes/unpublishes a
// client's app through these.
// `pub`, beside `publish_one`: whoever calls it says who records the audit row.

/// `POST /admin/apps/{id}/functions/{name}/runs` — trigger a one-off background
/// run of a custom-app Oxy Function as a job (the manual "run now" that isn't
/// tied to a cron schedule). An optional JSON request body is handed to the
/// function as its `req` input params (same shape a route invocation receives);
/// an empty body runs it with no params. Enqueues a durable task on the global
/// fleet and returns its `run_id`; the caller watches it in the orchestrator
/// dashboard. Thin transport: parse input → enqueue → serialize (the work is in
/// the function runtime, through the `FunctionRuns` port).
///
/// `?environment=<name>` queues the run in that app environment instead
/// (`environment_scope::run_in_environment`): it resolves that environment's
/// build and, outside production, runs only a function that build marks
/// `"check": true`. Without the parameter nothing changes, the bare `400`
/// included.
///
/// `?as=schedule` runs a scheduled function once as its schedule would, in
/// production or the named environment (`run_as_schedule`).
pub async fn run_function_job(
    // What the run is queued through: the function runtime's trigger; and the
    // console port, whose saga stamps a publish token's audit row.
    (State(runs), State(lifecycle)): (State<Arc<dyn FunctionRuns>>, State<Arc<dyn AppLifecycle>>),
    // The authenticated user, with the key or token the request used: what
    // the queued run is audited as, whatever the credential (`run_audit`).
    actor: oxy_surface_core::audit::RequestActor,
    // Present iff authenticated via an app publish token. Such a token may run
    // an app's **checks** and nothing else — see `machine_may_run` below — and
    // only in production: `environment_scope` refuses it anywhere else.
    marker: Option<axum::Extension<oxy_authn::types::AppPublishTokenAuth>>,
    // The function, and where and how to run it (`?environment=`, `?as=`).
    (Path((id, name)), Query(q)): (
        Path<(Uuid, String)>,
        Query<crate::admin::apps::run_as_schedule::RunJobQuery>,
    ),
    body: axum::body::Bytes,
) -> Result<Json<RunFunctionJobResponse>, crate::admin::apps::environment_scope::RouteError> {
    let marker = marker.as_ref().map(|axum::Extension(marker)| marker);
    if let Some(run_as) = q.run_as.as_deref() {
        let request = crate::admin::apps::run_as_schedule::ScheduleNowRequest {
            id,
            name: &name,
            environment: q.environment.as_deref(),
            run_as,
            body: &body,
        };
        let ports = (runs.as_ref(), lifecycle.as_ref());
        return crate::admin::apps::run_as_schedule::queue(ports, &actor, marker, request)
            .await
            .map(Json);
    }
    let input = parse_input(&body)?;
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("run_function_job DB connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let asked = crate::admin::apps::run_audit::Asked {
        actor: &actor,
        marker,
        lifecycle: lifecycle.as_ref(),
    };
    let target = (id, name.as_str());
    let queue = (&db, runs.as_ref());
    match q.environment.as_deref() {
        None => run_production(queue, asked, target, input).await,
        Some(raw) => run_named_environment(queue, asked, target, raw, input).await,
    }
}

/// Empty body → no params; a non-empty body must be valid JSON.
fn parse_input(body: &[u8]) -> Result<Option<serde_json::Value>, StatusCode> {
    if body.is_empty() {
        return Ok(None);
    }
    serde_json::from_slice::<serde_json::Value>(body)
        .map(Some)
        .map_err(|_| StatusCode::BAD_REQUEST)
}

/// No environment named is production.
async fn run_production(
    (db, runs): (&sea_orm::DatabaseConnection, &dyn FunctionRuns),
    asked: crate::admin::apps::run_audit::Asked<'_>,
    (id, name): (Uuid, &str),
    input: Option<serde_json::Value>,
) -> Result<Json<RunFunctionJobResponse>, crate::admin::apps::environment_scope::RouteError> {
    // A sandbox agent token queues a run in a sandbox it created and nowhere
    // else: refused here, in the handler, whatever the route allow-list in
    // front of it admits.
    if crate::admin::apps::agent_scope::token_of(&asked.actor.user).is_some() {
        return Err(crate::admin::apps::agent_scope::not_found().into());
    }
    if let Some(marker) = asked.marker {
        machine_may_run(db, marker, id, name).await?;
    }
    let queued = run_in_production((db, runs), id, name, input).await?;
    let run = (name, queued.run_id.as_str());
    crate::admin::apps::run_audit::run_queued_in_production(db, asked, id, run).await;
    Ok(Json(queued))
}

async fn run_named_environment(
    (db, runs): (&sea_orm::DatabaseConnection, &dyn FunctionRuns),
    asked: crate::admin::apps::run_audit::Asked<'_>,
    (id, name): (Uuid, &str),
    raw: &str,
    input: Option<serde_json::Value>,
) -> Result<Json<RunFunctionJobResponse>, crate::admin::apps::environment_scope::RouteError> {
    use crate::admin::apps::environment_scope;
    let (user, marker) = (&asked.actor.user, asked.marker);
    let agent = crate::admin::apps::agent_scope::token_of(user);
    // A token scoped to another app gets one answer whether or not this id
    // exists (the scope middleware already refused it; this holds if that
    // layer is ever reordered). Then the environment is resolved BEFORE the
    // function is looked at, so a token naming a non-production one is refused
    // as such; a token that named production still faces `machine_may_run`.
    if marker.is_some_and(|marker| !token_names_app(marker, id)) {
        return Err(StatusCode::FORBIDDEN.into());
    }
    let (app, environment) = environment_scope::admit(db, id, user, marker, raw).await?;
    if let Some(marker) = marker {
        machine_may_run(db, marker, id, name).await?;
    }
    let queued =
        environment_scope::run_in_environment((db, runs), &app, &environment, name, input, agent)
            .await?;
    let run = (name, queued.run_id.as_str());
    crate::admin::apps::run_audit::run_queued(db, asked, &app, &environment, run).await;
    Ok(Json(queued))
}

/// Run now as it has always been: production, by the trigger that names no
/// environment, answering a bare `400` for anything it cannot queue.
async fn run_in_production(
    (db, runs): (&sea_orm::DatabaseConnection, &dyn FunctionRuns),
    id: Uuid,
    name: &str,
    input: Option<serde_json::Value>,
) -> Result<RunFunctionJobResponse, StatusCode> {
    let asked = Asked {
        trigger: FunctionJobTrigger::Manual,
        environment: &AppEnvironment::Production,
        credential_token_id: None,
    };
    let run_id = runs
        .queue(db, (id, name), input, asked)
        .await
        .map_err(|e| {
            tracing::warn!("run_function_job failed for {id}/{name}: {e}");
            StatusCode::BAD_REQUEST
        })?;
    Ok(RunFunctionJobResponse {
        run_id,
        environment: AppEnvironment::Production.name(),
    })
}

/// Whether an app-scoped publish token names the app being asked for.
///
/// `app_publish_token_scope` already refuses another app's id for every path on
/// the surface, so by the time a request reaches here this is true. It is
/// re-checked anyway because it is one comparison and the alternative is a
/// handler whose only protection is a middleware someone could reorder: the
/// manifest check below cannot be moved up there, so this one stays down here
/// beside it. A token with no `app_id` is not app-scoped at all and passes.
pub(in crate::admin::apps) fn token_names_app(
    marker: &oxy_authn::types::AppPublishTokenAuth,
    id: Uuid,
) -> bool {
    marker.app_id.is_none_or(|scoped| scoped == id)
}

/// Whether an app-publish-token request may run `name` on app `id`.
///
/// Two conditions, both fail-closed, because the scope middleware admits the
/// path and a path says nothing about what the function does:
///
/// 1. **Its own app.** An app-scoped token (OIDC-minted, or partner-minted)
///    carries the app it was issued for; running any other app's function is
///    refused even when the token's user could reach it by other means.
/// 2. **A declared check.** The manifest must mark the function
///    `"check": true`. The grant's justification is that a token which may
///    already publish arbitrary code to an app can already cause any side
///    effect that app can — so letting it run *that app's own declared checks*
///    adds nothing. That argument holds only while the function is one the app
///    declared as a check; it does not extend to "any function of that app",
///    which could email customers or move money.
///
/// A staff token with no `app_id` still faces condition 2: it is a machine
/// credential either way.
pub(in crate::admin::apps) async fn machine_may_run(
    db: &sea_orm::DatabaseConnection,
    marker: &oxy_authn::types::AppPublishTokenAuth,
    id: Uuid,
    name: &str,
) -> Result<(), StatusCode> {
    if !token_names_app(marker, id) {
        tracing::warn!(
            token_app = ?marker.app_id,
            requested_app = %id,
            "app publish token tried to run a function of another app"
        );
        return Err(StatusCode::FORBIDDEN);
    }
    let app = apps::Entity::find_by_id(id)
        .one(db)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    // The build the run will use, resolved the way `list_functions` does.
    let active = oxy_custom_apps::env_resolve::load_environment_builds(db, &app)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .active();
    let Some(build_id) = active else {
        return Err(StatusCode::NOT_FOUND);
    };
    let row = AppFunctions::find()
        .filter(app_functions::Column::BuildId.eq(build_id))
        .filter(app_functions::Column::Name.eq(name))
        .one(db)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    // The one reader of the flag (`oxy-custom-apps`'), shared with the rule
    // that admits a check run outside production.
    if !oxy_custom_apps_runtime::function_runs::manifest_marks_check(row.manifest_json.as_ref()) {
        tracing::warn!(
            app = %id,
            function = %name,
            "app publish token tried to run a function the manifest does not mark as a check"
        );
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
