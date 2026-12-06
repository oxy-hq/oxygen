//! `GET /api/customer-apps/{id}/environments/{name}/outbox?limit=N` — the
//! email and notifications an environment captured instead of sending
//! (`oxy_custom_apps::outbox`), newest first.
//!
//! The same door as `…/tail`, which reads the same function output
//! (`custom_apps_tail::admission`): the app's admins with non-production
//! reach, and a sandbox agent token for a sandbox it created. Production has
//! no outbox: `409 production_has_no_planes`.
//!
//! `?limit=` is a whole number of at least 1; more than
//! [`MAX_LIMIT`](oxy_custom_apps::outbox::MAX_LIMIT) answers that many.
//! The answer is `{"messages": [...], "has_more": bool}`.
//!
//! Beside the tail's door since custom-apps split C6-prep (it was
//! `custom_apps_sandboxes::outbox`); its production refusal is the one the
//! sandboxes answer, word for word (`SandboxError::ProductionHasNoPlanes`).

use axum::extract::{Path, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_authn::types::AppPublishTokenAuth;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use serde::Deserialize;
use uuid::Uuid;

use super::admission::{self, TailError};
use oxy_custom_apps::outbox::{self as outbox, DEFAULT_LIMIT, MAX_LIMIT};

#[derive(Debug, Deserialize)]
pub struct OutboxQuery {
    /// Taken as text so a malformed value is this route's `invalid_limit`,
    /// not the framework's plain-text rejection.
    limit: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum OutboxError {
    #[error(transparent)]
    Refused(#[from] TailError),
    /// `409 production_has_no_planes`, as the sandboxes' own refusal of the
    /// same thing reads.
    #[error("production has no planes: only staging and sandboxes choose their planes' modes")]
    ProductionHasNoPlanes,
    #[error("limit must be a whole number of at least 1 (at most {MAX_LIMIT} are answered)")]
    InvalidLimit,
    #[error("the outbox could not be read; retry shortly")]
    Unavailable,
}

impl IntoResponse for OutboxError {
    fn into_response(self) -> Response {
        let message = self.to_string();
        let (status, code) = match self {
            Self::Refused(refused) => return refused.into_response(),
            Self::ProductionHasNoPlanes => (StatusCode::CONFLICT, "production_has_no_planes"),
            Self::InvalidLimit => (StatusCode::BAD_REQUEST, "invalid_limit"),
            Self::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "outbox_unavailable"),
        };
        (
            status,
            Json(serde_json::json!({ "error": code, "message": message })),
        )
            .into_response()
    }
}

/// `limit`, when given, as a count in range; more than the maximum is the
/// maximum.
fn parse_limit(raw: Option<&str>) -> Result<usize, OutboxError> {
    let Some(raw) = raw.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return Ok(DEFAULT_LIMIT);
    };
    match raw.parse::<usize>() {
        Ok(0) | Err(_) => Err(OutboxError::InvalidLimit),
        Ok(limit) => Ok(limit.min(MAX_LIMIT)),
    }
}

/// `GET /api/customer-apps/{id}/environments/{name}/outbox`
pub async fn list(
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    marker: Option<Extension<AppPublishTokenAuth>>,
    Path((id, name)): Path<(Uuid, String)>,
    Query(query): Query<OutboxQuery>,
) -> Result<Json<outbox::Page>, OutboxError> {
    // Syntax only, so it says nothing about the app to a caller the gates
    // below would turn away.
    let limit = parse_limit(query.limit.as_deref())?;
    let admitted = admission::admit(&user, marker.is_some(), id, &name).await?;
    let environment = AppEnvironment::parse(&admitted.target.environment)
        .ok_or_else(|| TailError::InvalidEnvironment(name.clone()))?;
    if environment == AppEnvironment::Production {
        return Err(OutboxError::ProductionHasNoPlanes);
    }
    outbox::list_newest_first(
        &outbox::silo(id, &environment),
        limit,
        admitted.target.since,
    )
    .await
    .map(Json)
    .map_err(|error| {
        tracing::error!(%error, app_id = %id, %name, "outbox: reading failed");
        OutboxError::Unavailable
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Absent or blank is the default; a count in range is itself; too many
    /// is the maximum; zero and anything that is not a whole number are
    /// refused rather than read as the default.
    #[test]
    fn a_limit_is_a_count_in_range() {
        assert_eq!(parse_limit(None).unwrap(), DEFAULT_LIMIT);
        assert_eq!(parse_limit(Some(" ")).unwrap(), DEFAULT_LIMIT);
        assert_eq!(parse_limit(Some("7")).unwrap(), 7);
        assert_eq!(parse_limit(Some("200")).unwrap(), MAX_LIMIT);
        assert_eq!(parse_limit(Some("5000")).unwrap(), MAX_LIMIT);
        for bad in ["0", "-1", "1.5", "many"] {
            assert!(
                matches!(parse_limit(Some(bad)), Err(OutboxError::InvalidLimit)),
                "{bad}"
            );
        }
    }

    /// Production is refused as the sandboxes refuse it: `409` and
    /// `{"error": "production_has_no_planes", "message": …}`, the same words.
    #[tokio::test]
    async fn production_is_refused_as_the_sandboxes_refuse_it() {
        let response = OutboxError::ProductionHasNoPlanes.into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("a body");
        let body: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(
            body,
            serde_json::json!({
                "error": "production_has_no_planes",
                "message": "production has no planes: only staging and sandboxes choose their \
                            planes' modes",
            })
        );
    }
}
