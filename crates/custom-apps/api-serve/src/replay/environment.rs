//! Which app environment a session-insights read is for, and who may read it.
//!
//! Recordings, heatmaps, the live view and the model's notes are production's
//! unless `?environment=` names another app environment. A non-production
//! environment is a staff tool, as its logs are (`logs::environment`): naming
//! one needs the app-admin gate the route already passed **and**
//! `may_open_non_production` (oxy-authz `Action::AppNonProduction`). A tenant's
//! own app admin therefore reads production's sessions and is refused staging's
//! and every sandbox's, which are Oxy staff's screens.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use oxy_custom_apps::authenticate::AuthOutcome;
use oxy_custom_apps::env_resolve::may_open_non_production;
use oxy_surface_core::custom_app_environment::AppEnvironment;

use super::read::environment_of;
use crate::insights_http::error_response;

/// The environment `raw` names, as the store takes it (`""` or `production`
/// for production), once the caller may read it. A malformed name is a `400`
/// before anything else; a non-production one is a `403` for a caller who may
/// not open the app's non-production environments.
pub(crate) async fn admitted_environment(
    outcome: &AuthOutcome,
    raw: Option<String>,
) -> Result<String, Response> {
    let environment = environment_of(raw)?;
    if environment.is_empty() || environment == "production" {
        return Ok(environment);
    }
    if AppEnvironment::parse(&environment).is_none() {
        return Err(error_response(
            StatusCode::BAD_REQUEST,
            "invalid environment",
        ));
    }
    if !may_open_non_production(&outcome.caller, &outcome.app).await {
        return Err((
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "error": "non_production_refused",
                "message": format!(
                    "the {environment} environment's sessions are open to Oxy staff who may open \
                     this app's non-production environments"
                ),
            })),
        )
            .into_response());
    }
    Ok(environment)
}
