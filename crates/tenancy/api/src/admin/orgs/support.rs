//! Error mapping shared by the org handlers.

use axum::http::StatusCode;

pub(super) fn internal<E: std::fmt::Display>(e: E) -> StatusCode {
    tracing::error!("orgs_admin internal error: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}
