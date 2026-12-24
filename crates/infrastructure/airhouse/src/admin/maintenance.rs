//! A tenant's maintenance control, as the Airhouse Admin API names it
//! (`GET|PUT /admin/v1/tenants/{id}/maintenance` and `POST .../maintenance/run`).
//!
//! A pause makes every later maintenance cycle skip the tenant; it does not stop
//! work already running. A run request starts nothing: the next cycle takes that
//! tenant first. An Airhouse older than the feature has no such routes, which is
//! [`MaintenanceError::NoRoute`].

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::limits::{MAX_MESSAGE_LEN, json_error, message_of};

#[cfg(test)]
mod tests;

/// Longest `reason` the engine accepts, in characters.
pub const MAX_REASON_CHARS: usize = 500;
/// Longest `paused_by` the engine accepts, in characters.
pub const MAX_PAUSED_BY_CHARS: usize = 200;

/// The engine's answer to all three calls. The times are RFC 3339 and passed
/// through as written; the pause fields are `null` when the tenant is not paused.
/// Fields the engine adds later are ignored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TenantMaintenance {
    pub tenant: String,
    pub paused: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub paused_by: Option<String>,
    #[serde(default)]
    pub paused_at: Option<String>,
    #[serde(default)]
    pub paused_until: Option<String>,
    /// A run request no maintenance cycle has picked up yet.
    #[serde(default)]
    pub run_requested_at: Option<String>,
}

/// A pause to set. `paused_by` is who the engine records; `paused_until` left
/// out means until someone resumes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pause {
    pub reason: String,
    pub paused_by: String,
    pub paused_until: Option<DateTime<Utc>>,
}

/// Why a maintenance call did not succeed. Every engine answer is exactly one of
/// these ([`refusal`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MaintenanceError {
    /// A value this module (or the engine) refuses. Carries the message to show.
    #[error("{0}")]
    Invalid(String),
    /// The engine has no such tenant (a `404` with its JSON error body).
    #[error("{0}")]
    TenantUnknown(String),
    /// The engine has no maintenance route: it predates the feature.
    #[error("this Airhouse build has no maintenance controls")]
    NoRoute,
    /// `409`: a run was asked for while the tenant is paused.
    #[error("maintenance is paused for this tenant")]
    Paused,
    /// `401`: the admin token was refused.
    #[error("Airhouse refused Oxy's admin token (401)")]
    Unauthorized,
    /// `403`.
    #[error("Airhouse refused the request (403)")]
    Forbidden,
    /// Anything else the engine did or did not do.
    #[error("{0}")]
    Upstream(String),
}

/// Check a pause before it is sent, against the engine's own rules. Returns it
/// with the reason trimmed and `paused_by` cut to the engine's length.
pub fn validate(pause: Pause, now: DateTime<Utc>) -> Result<Pause, String> {
    let reason = pause.reason.trim();
    if reason.is_empty() {
        return Err("reason is required to pause maintenance".into());
    }
    if reason.chars().count() > MAX_REASON_CHARS {
        return Err(format!(
            "reason must be at most {MAX_REASON_CHARS} characters"
        ));
    }
    if pause.paused_until.is_some_and(|until| until <= now) {
        return Err("paused_until must be in the future".into());
    }
    Ok(Pause {
        reason: reason.to_string(),
        paused_by: pause.paused_by.chars().take(MAX_PAUSED_BY_CHARS).collect(),
        paused_until: pause.paused_until,
    })
}

/// The one outcome of a response that was not a success. A `404` is told apart by
/// its body: the engine's JSON error is "no such tenant", an empty or other body
/// is the router's, so there is no such route.
pub fn refusal(status: u16, body: &str) -> MaintenanceError {
    match status {
        400 => {
            let m = message_of(body);
            MaintenanceError::Invalid(if m.is_empty() {
                "Airhouse refused this request".to_string()
            } else {
                m
            })
        }
        404 => match json_error(body) {
            Some(m) => MaintenanceError::TenantUnknown(m.chars().take(MAX_MESSAGE_LEN).collect()),
            None => MaintenanceError::NoRoute,
        },
        405 => MaintenanceError::NoRoute,
        409 => MaintenanceError::Paused,
        401 => MaintenanceError::Unauthorized,
        403 => MaintenanceError::Forbidden,
        s => {
            let m = message_of(body);
            MaintenanceError::Upstream(if m.is_empty() {
                format!("Airhouse answered {s}")
            } else {
                format!("Airhouse answered {s}: {m}")
            })
        }
    }
}
