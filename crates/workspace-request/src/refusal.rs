//! The `{ message }` envelope the semantic routes answer a refusal in
//! (domain S3-3d): the workspace runtime's `scan_source::ErrorResponse` and
//! `semantic_err`, the same shape, for the surfaces that no longer name the
//! runtime. Both exist until the runtime is re-tiered (S3-7) and may name
//! this crate.

use axum::{extract, http::StatusCode};
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub struct ErrorResponse {
    pub message: String,
}

pub fn semantic_err(
    status: StatusCode,
    message: String,
) -> (StatusCode, extract::Json<ErrorResponse>) {
    (status, extract::Json(ErrorResponse { message }))
}
