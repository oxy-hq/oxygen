//! The custom-app function route's door for a frontline device's own token
//! (`Authorization: Bearer oxy_dvc_…`). The threat reasoning is
//! `oxy_authn::frontline_device_token`'s module doc; this is where it is
//! enforced.
//!
//! In order, each refusal before anything after it runs:
//!
//! 1. **Production only.** A device calls the live app; a request addressing
//!    staging or a sandbox answers `404`, as an app it may not call does.
//! 2. **The token.** It must parse, carry its MAC for the device it names, be
//!    unexpired, and that device's row — read now, uncached — must be bound,
//!    unrevoked and still hold the secret the token was minted from. Every
//!    miss is one `401`, so a revoked, re-enrolled, unknown or forged device
//!    reads the same.
//! 3. **The app.** Of the device's org and granted to it by an org admin, and
//!    the model agreeing (`oxy_custom_apps::authenticate::authorize_device`).
//!    Unknown, another org's and ungranted are one `404`.
//!
//! The function then has to declare `"devices": true` (the run's own check,
//! `admit_route_call`, `403 FunctionNotForDevices`).

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use oxy_authn::frontline_device_token::{self, Presented};
use oxy_custom_apps::authenticate::{AuthOutcome, DevicePrincipal};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use tracing::error;

use crate::custom_apps_gate_auth::{gate_auth, master_key};

/// Admit a device's call, or the refusal to answer with.
pub(crate) async fn admit(
    presented: Option<Presented>,
    environment: &AppEnvironment,
    org_slug: &str,
    app_slug: &str,
) -> Result<AuthOutcome, Response> {
    if *environment != AppEnvironment::Production {
        return Err(StatusCode::NOT_FOUND.into_response());
    }
    let Some(presented) = presented else {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    };
    let auth = gate_auth();
    let db = auth.platform.connect().await.map_err(|e| {
        error!("device call: database unavailable: {e}");
        StatusCode::SERVICE_UNAVAILABLE.into_response()
    })?;
    let device =
        frontline_device_token::authenticate(&db, &presented, &master_key(), chrono::Utc::now())
            .await
            .map_err(|e| {
                error!("device call: device lookup failed: {e}");
                StatusCode::SERVICE_UNAVAILABLE.into_response()
            })?
            .ok_or_else(|| StatusCode::UNAUTHORIZED.into_response())?;
    let principal = DevicePrincipal {
        id: device.id,
        org_id: device.org_id,
        location_id: device.location_id,
        name: device.name,
    };
    oxy_custom_apps::authenticate::authorize_device(
        &db,
        (org_slug, app_slug),
        principal,
        auth.authz,
    )
    .await
    .map_err(IntoResponse::into_response)
}
