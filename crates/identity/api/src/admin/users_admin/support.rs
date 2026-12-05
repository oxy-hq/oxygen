//! Error bodies and the last-owner rule the user directory's handlers share.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use entity::org_members::OrgRole;
use serde::Serialize;
use uuid::Uuid;

pub(super) fn internal<E: std::fmt::Display>(e: E) -> StatusCode {
    tracing::error!("users_admin internal error: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}

pub(super) fn internal_resp<E: std::fmt::Display>(e: E) -> Response {
    tracing::error!("users_admin internal error: {e}");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

#[derive(Serialize)]
pub(super) struct ErrorBody {
    code: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
}

pub(super) fn error_body(
    status: StatusCode,
    code: &'static str,
    message: Option<String>,
) -> Response {
    (status, Json(ErrorBody { code, message })).into_response()
}

/// Pure helper that captures the last-owner guard policy used by both
/// `update_role` and `remove_from_org`. Returns `true` when the operation
/// would strip the org of its last Owner and must be rejected.
///
/// - `current_owners` — distinct Owner user ids on the org right now.
/// - `target_user_id` — the user being demoted or removed.
/// - `new_role` — `Some(role)` for an update, `None` for a removal.
pub(super) fn would_strand_owner(
    current_owners: &[Uuid],
    target_user_id: Uuid,
    new_role: Option<&OrgRole>,
) -> bool {
    let target_is_owner = current_owners.contains(&target_user_id);
    if !target_is_owner {
        return false;
    }
    let demoting = match new_role {
        Some(OrgRole::Owner) => false,
        Some(_) | None => true,
    };
    demoting && current_owners.len() <= 1
}
