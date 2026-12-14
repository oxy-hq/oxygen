//! The session insights' error body and their read store, as the operator logs
//! in `oxy-api-custom-apps-operate` answer them: a private copy, since a surface
//! may not depend on a sibling surface (custom-apps split C7).

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

/// `{"error": message}` with `status`.
pub(crate) fn error_response(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

/// Observability off is not an error: it is the default on a dev box. 501 says
/// the capability is absent, distinct from a 500 that reads as "the query broke".
pub(crate) fn store_or_501()
-> Result<&'static std::sync::Arc<dyn oxy_observability::ObservabilityStore>, Response> {
    oxy_observability::global::get_global().ok_or_else(|| {
        error_response(
            StatusCode::NOT_IMPLEMENTED,
            "observability capture is not configured (OXY_OBSERVABILITY_BACKEND)",
        )
    })
}
