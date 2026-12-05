//! `GET /admin/users`: the directory list.

use axum::extract::{OriginalUri, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_platform::db::establish_connection;
use oxy_surface_core::pagination;

use super::directory::{DirectoryError, list_directory};
use super::dto::ListUsersQuery;
use super::support::internal;
use crate::admin::user_scope;

impl From<DirectoryError> for StatusCode {
    fn from(e: DirectoryError) -> Self {
        match e {
            DirectoryError::BadRequest => StatusCode::BAD_REQUEST,
            DirectoryError::Db(e) => internal(e),
        }
    }
}

/// `GET /admin/users` — the directory.
///
/// **Narrowed by the caller's grant, in the query**, ahead of the paging: a bounded
/// grant lists the members of the orgs it reaches, so pages are full and `rel="next"`
/// is exact, and each row's org-owned summary (count, top role, partners) counts only
/// those orgs. A user in no org is listed to an unbounded grant and the Global Owner
/// only (`user_scope`).
///
/// Thin transport: resolve the caller's reach, run [`list_directory`], page the result.
pub async fn list_users(
    AuthenticatedUserExtractor(actor): AuthenticatedUserExtractor,
    OriginalUri(uri): OriginalUri,
    Query(q): Query<ListUsersQuery>,
) -> Result<Response, StatusCode> {
    let db = establish_connection().await.map_err(internal)?;
    let reach = user_scope::user_scope(&db, &actor).await?;
    let listed = list_directory(&db, reach.as_deref(), &q).await?;
    // `page` here is 0-indexed, which is exactly why the caller is handed a URL
    // rather than a number to increment: `admin/explorer.rs` counts from 1
    // under the same parameter name.
    Ok(pagination::page(
        listed.rows,
        listed.has_more,
        &uri,
        // Saturating so `?page=<u64::MAX>` cannot panic a debug build; the
        // offset saturates for the same reason.
        &[("page", listed.page.saturating_add(1).to_string())],
    )
    .with_total(listed.total)
    .into_response())
}
