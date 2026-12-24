//! A tenant's query limits, as the Airhouse Admin API names them
//! (`GET|PUT /admin/v1/tenants/{id}/limits`).
//!
//! Three limits can be overridden per tenant, and nothing else: the engine
//! refuses an unknown field (`deny_unknown_fields`), so this module's types
//! carry exactly those three names. `PUT` replaces the whole override: a
//! limit that is `null` (or left out) is cleared, back to the server default.
//!
//! The bounds are the engine's (`tenant_limits.rs`, `MAX_*_BOUND`). Oxy checks
//! them before it sends, so a value the engine would refuse never leaves Oxy;
//! the engine's own refusal (its message, which also knows the deployment's
//! ceiling) still comes through when the two disagree.

use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

/// Largest `max_concurrent_queries` an override may name.
pub const MAX_CONCURRENT_QUERIES_BOUND: i64 = 10_000;
/// Largest `query_timeout_secs` an override may name: one day.
pub const QUERY_TIMEOUT_SECS_BOUND: i64 = 86_400;
/// Largest `max_result_rows` an override may name.
pub const MAX_RESULT_ROWS_BOUND: i64 = 1_000_000_000;

/// The overrides of one tenant, and the body of a `PUT`. `None` is "no
/// override" for that limit and goes on the wire as `null`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitOverrides {
    #[serde(default)]
    pub max_concurrent_queries: Option<i64>,
    #[serde(default)]
    pub query_timeout_secs: Option<i64>,
    #[serde(default)]
    pub max_result_rows: Option<i64>,
}

/// One value per limit, as the engine reports `default`, `ceiling` and
/// `effective`. `None` is unlimited.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitView {
    #[serde(default)]
    pub max_concurrent_queries: Option<u64>,
    #[serde(default)]
    pub query_timeout_secs: Option<u64>,
    #[serde(default)]
    pub max_result_rows: Option<u64>,
}

/// The engine's answer to `GET` and `PUT`. Fields the engine adds later are
/// ignored on read (`admin-api.mdx`, "Compatibility").
///
/// Read as the engine writes it (`override`) and served to the console as
/// `overrides`, a plain property name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TenantLimits {
    pub tenant: String,
    #[serde(rename(deserialize = "override", serialize = "overrides"))]
    pub overrides: LimitOverrides,
    /// What applies with no override, on the server that answered.
    pub default: LimitView,
    /// The most an override may raise a limit to.
    pub ceiling: LimitView,
    /// What the tenant's statements run under now.
    pub effective: LimitView,
    /// RFC 3339; absent when there is no override.
    #[serde(default)]
    pub updated_at: Option<String>,
}

/// Why a limits call did not succeed. Every engine answer is exactly one of
/// these ([`refusal`]), so a caller tells "bad value" from "old engine" from
/// "engine down" without reading text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LimitsError {
    /// A value the bounds (or the engine, with its deployment's ceiling)
    /// refuse. Carries the message to show as is.
    #[error("{0}")]
    Invalid(String),
    /// The engine has no such tenant (a `404` with its JSON error body).
    #[error("{0}")]
    TenantUnknown(String),
    /// The engine has no limits route: it predates the feature.
    #[error("this Airhouse version has no per-tenant limits")]
    NoRoute,
    /// `401`: the admin token was refused.
    #[error("Airhouse refused Oxy's admin token (401)")]
    Unauthorized,
    /// `403`.
    #[error("Airhouse refused the request (403)")]
    Forbidden,
    /// Anything else the engine did or did not do: down, `5xx`, a body that is
    /// not the shape above, an unexpected status.
    #[error("{0}")]
    Upstream(String),
}

/// Check an override against the engine's absolute bounds. The messages are
/// the engine's own, for the bounds that do not depend on the deployment.
pub fn validate(o: &LimitOverrides) -> Result<(), String> {
    check(
        "max_concurrent_queries",
        o.max_concurrent_queries,
        MAX_CONCURRENT_QUERIES_BOUND,
    )?;
    check(
        "query_timeout_secs",
        o.query_timeout_secs,
        QUERY_TIMEOUT_SECS_BOUND,
    )?;
    check("max_result_rows", o.max_result_rows, MAX_RESULT_ROWS_BOUND)
}

fn check(name: &str, value: Option<i64>, bound: i64) -> Result<(), String> {
    let Some(v) = value else { return Ok(()) };
    if v < 1 {
        return Err(format!(
            "{name} must be a positive integer (got {v}); send null to remove the override"
        ));
    }
    if v > bound {
        return Err(format!("{name} must be at most {bound} (got {v})"));
    }
    Ok(())
}

/// The longest engine text kept in an error: enough for its message, not a
/// whole HTML error page.
pub(crate) const MAX_MESSAGE_LEN: usize = 300;

/// The engine's `{"error": "..."}` text, if the body is that shape.
pub(crate) fn json_error(body: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    v.get("error")?.as_str().map(str::to_string)
}

/// The text to show for a body: the engine's `error`, else the raw text,
/// bounded.
pub(crate) fn message_of(body: &str) -> String {
    let text = json_error(body).unwrap_or_else(|| body.trim().to_string());
    text.chars().take(MAX_MESSAGE_LEN).collect()
}

/// The one outcome of a response that was not a `200`. Total: any status and
/// any body maps to exactly one [`LimitsError`], and none panics.
///
/// The engine's errors are `{"error": "..."}` and carry no code, so a `404` is
/// told apart by its body: the JSON error is "no such tenant"; an empty or
/// other body is the router's, which means no limits route (an older engine).
/// A `405` is the same answer.
pub fn refusal(status: u16, body: &str) -> LimitsError {
    match status {
        400 => {
            let m = message_of(body);
            LimitsError::Invalid(if m.is_empty() {
                "Airhouse refused these limits".to_string()
            } else {
                m
            })
        }
        404 => match json_error(body) {
            Some(m) => LimitsError::TenantUnknown(m.chars().take(MAX_MESSAGE_LEN).collect()),
            None => LimitsError::NoRoute,
        },
        405 => LimitsError::NoRoute,
        401 => LimitsError::Unauthorized,
        403 => LimitsError::Forbidden,
        s => {
            let m = message_of(body);
            LimitsError::Upstream(if m.is_empty() {
                format!("Airhouse answered {s}")
            } else {
                format!("Airhouse answered {s}: {m}")
            })
        }
    }
}
