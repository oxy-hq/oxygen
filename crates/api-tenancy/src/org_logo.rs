//! Org-level logo upload / remove / read. The uploaded image white-labels the
//! workspace HQ chrome (rail tile + HQ heading) and marks the org wherever
//! orgs are listed. Bytes live inline on the organization row. Two routes
//! serve them: `get_org_logo` here, keyed by org, and `workspace_logo`, keyed
//! by workspace.
//!
//! Writes are admin-gated via the `OrgAdmin` extractor (same bar as renaming
//! the org); the read is open to every member.
//! The image is sent as a raw request body with its `Content-Type` header —
//! no multipart — which keeps both the handler and the frontend trivial.

use axum::body::Bytes;
use axum::extract::Path;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use chrono::Utc;
use entity::organizations;
use oxy_auth::extractor::AuthenticatedUserExtractor;
use oxy_platform::db::establish_connection;
use sea_orm::{ActiveModelTrait, ActiveValue, EntityTrait};
use uuid::Uuid;

use oxy_server_authz::org_context::OrgContextExtractor;
use oxy_server_authz::role_guards::OrgAdmin;

/// Logos are tiny; cap well below axum's default 2 MB body limit.
const MAX_LOGO_BYTES: usize = 1024 * 1024; // 1 MB

// `image/svg+xml` is intentionally allowed: SVG is the ideal logo format, and
// the stored-XSS risk it carries (inline `<script>`) is neutralized at the
// serving boundary — `workspace_logo::logo_response` serves every logo with
// `Content-Disposition: attachment` + a sandboxing CSP, so a malicious SVG
// cannot execute even via direct navigation. Do NOT drop SVG here as a "fix"
// without first removing those serve-time headers.
const ALLOWED_TYPES: [&str; 5] = [
    "image/svg+xml",
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/gif",
];

/// The base content type (sans `; charset=…`) if it's an allowed image kind.
fn allowed_content_type(headers: &HeaderMap) -> Option<&'static str> {
    let raw = headers.get(header::CONTENT_TYPE)?.to_str().ok()?;
    let base = raw.split(';').next()?.trim();
    ALLOWED_TYPES
        .iter()
        .copied()
        .find(|t| t.eq_ignore_ascii_case(base))
}

/// `GET /orgs/{org_id}/logo` — the org's uploaded logo, or 404 (the frontend
/// then draws the name initial). Any member may read it: it is the mark beside
/// the org's name wherever orgs are listed (the org switchers), including an
/// org that has no workspace yet, which `/{workspace_id}/logo` cannot reach.
/// Membership is `org_middleware`'s check; the bytes ride the row it loaded.
pub async fn get_org_logo(
    OrgContextExtractor(ctx): OrgContextExtractor,
) -> Result<Response, StatusCode> {
    let bytes = ctx.org.logo.ok_or(StatusCode::NOT_FOUND)?;
    let mime = ctx
        .org
        .logo_content_type
        .unwrap_or_else(|| "image/png".to_string());
    Ok(crate::workspace_logo::logo_response(mime, bytes))
}

/// `PUT /orgs/{org_id}/logo` — store the raw image bytes on the org row.
pub async fn upload_org_logo(
    OrgAdmin(ctx): OrgAdmin,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, StatusCode> {
    let Some(content_type) = allowed_content_type(&headers) else {
        return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    };
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    if body.len() > MAX_LOGO_BYTES {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }

    let db = establish_connection().await.map_err(|e| {
        tracing::error!("upload_org_logo DB connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let mut active: organizations::ActiveModel =
        oxy_server_authz::org_rows::stored_org_row(&ctx.org).into();
    active.logo = ActiveValue::Set(Some(body.to_vec()));
    active.logo_content_type = ActiveValue::Set(Some(content_type.to_string()));
    // Bump updated_at so the frontend's `?v=updated_at` cache-bust changes
    // and the already-rendered rail/heading <img> refetches the new logo.
    active.updated_at = ActiveValue::Set(Utc::now().fixed_offset());
    active.update(&db).await.map_err(|e| {
        tracing::error!("upload_org_logo update failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /orgs/{org_id}/logo` — clear the org logo (revert to the
/// code-first file, then the name initial).
pub async fn delete_org_logo(OrgAdmin(ctx): OrgAdmin) -> Result<StatusCode, StatusCode> {
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("delete_org_logo DB connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let mut active: organizations::ActiveModel =
        oxy_server_authz::org_rows::stored_org_row(&ctx.org).into();
    active.logo = ActiveValue::Set(None);
    active.logo_content_type = ActiveValue::Set(None);
    active.updated_at = ActiveValue::Set(Utc::now().fixed_offset());
    active.update(&db).await.map_err(|e| {
        tracing::error!("delete_org_logo update failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    Ok(StatusCode::NO_CONTENT)
}

// ── Admin (Oxy-staff) tenant-logo surface ──────────────────────────────────
//
// The `OrgAdmin`-gated handlers above serve an org's own admins. A *global*
// Oxy admin managing tenants is not a member of the target org, so `OrgAdmin`
// would reject them — these variants are keyed by the `org_id` path and gated
// by the admin router (`/api/admin/orgs/*`) instead. GET is fetched via the
// authenticated API client (JWT rides along), so no public image endpoint is
// needed.

/// Load the target org or map to a `StatusCode`.
async fn load_org_for_admin(org_id: Uuid) -> Result<organizations::Model, StatusCode> {
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("admin org logo DB connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    organizations::Entity::find_by_id(org_id)
        .one(&db)
        .await
        .map_err(|e| {
            tracing::error!("admin org logo load failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .ok_or(StatusCode::NOT_FOUND)
}

/// `GET /api/admin/orgs/{org_id}/logo` — the org's uploaded logo bytes, or 404
/// (the frontend then renders the name initial). Same XSS-hardening headers as
/// every other logo serve path.
pub async fn admin_get_org_logo(
    AuthenticatedUserExtractor(actor): AuthenticatedUserExtractor,
    Path(org_id): Path<Uuid>,
) -> Result<Response, StatusCode> {
    // Scope. These three sit on `orgs_admin::router()`, which every other route fenced —
    // they were missed because they are implemented HERE, in a file about images, which
    // is the same shape `admin::scope`'s module doc says has now been got wrong four
    // times: mounted in a fenced router, implemented in an unfenced file.
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("org logo: DB connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    oxy_server_authz::staff::scope::deny_out_of_scope(&db, &actor, org_id).await?;
    let org = load_org_for_admin(org_id).await?;
    let bytes = org.logo.ok_or(StatusCode::NOT_FOUND)?;
    let mime = org
        .logo_content_type
        .unwrap_or_else(|| "image/png".to_string());
    Ok(crate::workspace_logo::logo_response(mime, bytes))
}

/// `PUT /api/admin/orgs/{org_id}/logo` — store raw image bytes for any tenant.
pub async fn admin_upload_org_logo(
    AuthenticatedUserExtractor(actor): AuthenticatedUserExtractor,
    Path(org_id): Path<Uuid>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, StatusCode> {
    // Scope. These three sit on `orgs_admin::router()`, which every other route fenced —
    // they were missed because they are implemented HERE, in a file about images, which
    // is the same shape `admin::scope`'s module doc says has now been got wrong four
    // times: mounted in a fenced router, implemented in an unfenced file.
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("org logo: DB connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    oxy_server_authz::staff::scope::deny_out_of_scope(&db, &actor, org_id).await?;

    let Some(content_type) = allowed_content_type(&headers) else {
        return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    };
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    if body.len() > MAX_LOGO_BYTES {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("admin_upload_org_logo DB connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let org = load_org_for_admin(org_id).await?;
    let mut active: organizations::ActiveModel = org.into();
    active.logo = ActiveValue::Set(Some(body.to_vec()));
    active.logo_content_type = ActiveValue::Set(Some(content_type.to_string()));
    active.updated_at = ActiveValue::Set(Utc::now().fixed_offset());
    active.update(&db).await.map_err(|e| {
        tracing::error!("admin_upload_org_logo update failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/admin/orgs/{org_id}/logo` — clear any tenant's logo.
pub async fn admin_delete_org_logo(
    AuthenticatedUserExtractor(actor): AuthenticatedUserExtractor,
    Path(org_id): Path<Uuid>,
) -> Result<StatusCode, StatusCode> {
    // Scope. These three sit on `orgs_admin::router()`, which every other route fenced —
    // they were missed because they are implemented HERE, in a file about images, which
    // is the same shape `admin::scope`'s module doc says has now been got wrong four
    // times: mounted in a fenced router, implemented in an unfenced file.
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("org logo: DB connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    oxy_server_authz::staff::scope::deny_out_of_scope(&db, &actor, org_id).await?;

    let org = load_org_for_admin(org_id).await?;
    let mut active: organizations::ActiveModel = org.into();
    active.logo = ActiveValue::Set(None);
    active.logo_content_type = ActiveValue::Set(None);
    active.updated_at = ActiveValue::Set(Utc::now().fixed_offset());
    active.update(&db).await.map_err(|e| {
        tracing::error!("admin_delete_org_logo update failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers_with(ct: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(header::CONTENT_TYPE, HeaderValue::from_str(ct).unwrap());
        h
    }

    #[test]
    fn accepts_known_image_types_and_strips_charset() {
        assert_eq!(
            allowed_content_type(&headers_with("image/png")),
            Some("image/png")
        );
        assert_eq!(
            allowed_content_type(&headers_with("image/svg+xml; charset=utf-8")),
            Some("image/svg+xml")
        );
        assert_eq!(
            allowed_content_type(&headers_with("IMAGE/PNG")),
            Some("image/png")
        );
    }

    /// A plain Member's context for an org holding `logo` (the read is open to
    /// every member, so the lowest role is the one worth asking as).
    fn member_of_org_with(logo: Option<(&str, &[u8])>) -> OrgContextExtractor {
        let now = Utc::now().fixed_offset();
        let org_id = Uuid::new_v4();
        OrgContextExtractor(contracts_authz::org_context::OrgContext {
            org: contracts_authz::OrgRow {
                id: org_id,
                name: "Acme".to_string(),
                slug: "acme".to_string(),
                logo: logo.map(|(_, bytes)| bytes.to_vec()),
                logo_content_type: logo.map(|(mime, _)| mime.to_string()),
                created_at: now,
                updated_at: now,
            },
            membership: contracts_authz::OrgMembership {
                id: Uuid::new_v4(),
                org_id,
                user_id: Uuid::new_v4(),
                role: contracts_authz::OrgRole::Member,
                created_at: now,
                updated_at: now,
            },
            is_global_override: false,
        })
    }

    #[tokio::test]
    async fn a_member_reads_the_uploaded_logo_behind_the_hardening_headers() {
        let resp = get_org_logo(member_of_org_with(Some(("image/svg+xml", b"<svg/>"))))
            .await
            .expect("an uploaded logo is served");
        let h = resp.headers();
        assert_eq!(h.get(header::CONTENT_TYPE).unwrap(), "image/svg+xml");
        // The same serve boundary as the workspace route: an SVG never runs.
        assert_eq!(h.get(header::CONTENT_DISPOSITION).unwrap(), "attachment");
        assert_eq!(
            h.get(header::CONTENT_SECURITY_POLICY).unwrap(),
            "default-src 'none'; sandbox"
        );
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&body[..], b"<svg/>");
    }

    #[tokio::test]
    async fn an_org_without_a_logo_answers_not_found() {
        assert_eq!(
            get_org_logo(member_of_org_with(None)).await.unwrap_err(),
            StatusCode::NOT_FOUND
        );
    }

    #[test]
    fn rejects_unknown_or_missing_types() {
        assert!(allowed_content_type(&headers_with("application/pdf")).is_none());
        assert!(allowed_content_type(&headers_with("text/html")).is_none());
        assert!(allowed_content_type(&HeaderMap::new()).is_none());
    }
}
