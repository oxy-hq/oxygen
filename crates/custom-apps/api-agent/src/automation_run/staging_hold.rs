//! What a non-production host's automation-run request is to do, decided
//! before anything is looked up or written (`staging_hold`). Its own module so
//! the handlers' file keeps its size.

use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use oxy_custom_apps::gate::CustomAppContext;
use oxy_custom_apps::staging_held::HeldLog;
use oxy_host_dispatch::custom_app_env_request::{env_request_error_response, request_environment};
use oxy_shared::custom_apps_planes::WorkspaceActionsMode;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use uuid::Uuid;

use super::{AUTOMATION_SURFACE, preview_mode};
use crate::agent_ask_staging::{non_production_app, refused, workspace_actions_mode};

/// `409 held_in_staging`: a custom app's staging may not start an automation
/// run at all (unlike an ask, nothing runs held). The body names the surface
/// so a bundle can tell this apart from every other refusal.
fn held_in_staging() -> Response {
    (
        StatusCode::CONFLICT,
        Json(serde_json::json!({
            "error": "held_in_staging",
            "surface": AUTOMATION_SURFACE,
            "what": "starting an automation run from an app's staging",
        })),
    )
        .into_response()
}

/// What a non-production host's automation-run request is to do, decided
/// before anything is looked up or written.
pub(super) enum Hold {
    /// Production: start the run as before.
    Proceed,
    /// Answered here: a refusal, or the `409 held_in_staging`.
    Answer(Response),
    /// `workspace-actions: preview`: run it as a preview dry run.
    Preview(Box<preview_mode::PreviewTarget>),
}

/// [`Hold`] for a staging or sandbox host's automation-run request. The
/// environment's `workspace-actions` plane decides, not its kind: `held`
/// records one `app.staging.held` row and answers `409 held_in_staging`,
/// `refused` answers the `404 EnvironmentRefused` an ask refuses with,
/// `preview` hands back the target to run. A caller who may not open the
/// environment gets that `404` too, and an unreadable plane `409`. Fail
/// closed: a lookup miss is a refusal, never a run.
pub(super) async fn staging_hold(
    held: &'static dyn HeldLog,
    gate: &CustomAppContext,
    headers: &HeaderMap,
    project_id: Uuid,
    automation_id: &str,
) -> Hold {
    let (db, user) = (&gate.db, &gate.user);
    let environment = match request_environment(headers) {
        Ok(AppEnvironment::Production) => return Hold::Proceed,
        Ok(environment) => environment,
        Err(e) => return Hold::Answer(env_request_error_response(&e)),
    };
    let Some(app) = non_production_app(db, headers, user, project_id, &environment).await else {
        return Hold::Answer(refused(&environment, "an automation run"));
    };
    let mode = match workspace_actions_mode(db, app.id, &environment).await {
        Ok(mode) => mode,
        Err(unreadable) => return Hold::Answer(unreadable),
    };
    let target = preview_mode::PreviewTarget {
        app,
        environment,
        held,
    };
    match mode {
        WorkspaceActionsMode::Refused => {
            Hold::Answer(refused(&target.environment, "an automation run"))
        }
        WorkspaceActionsMode::Preview => Hold::Preview(Box::new(target)),
        WorkspaceActionsMode::Held => {
            preview_mode::record_run_request(db, &target, user, automation_id, AUTOMATION_SURFACE)
                .await;
            Hold::Answer(held_in_staging())
        }
    }
}
