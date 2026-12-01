//! Which requests are served from a preview, and the headers that say so.
//!
//! The rule itself, with no authorization in it: [`for_request`] takes the
//! staff check as a parameter ([`MayPreview`]), and `preview_pin_authz` is the
//! one caller, which hands it the `WorkspacePreviewer` decision. It was
//! `oxy_previews::pin` from 2026-11-22 (the decompose's P1) and came here in
//! depth E4 (2026-11-29), with the one registry read it makes
//! ([`previewed_at`]): the workspace middleware is its only user, and the
//! workspace runtime may not depend on `oxy-previews`.
//!
//! A preview request carries `x-oxy-preview-revision: <revision_id>`. The
//! frontend also sends `?branch=<label>`, but only for its own cache keys:
//! `?branch=` alone is what the IDE sends while someone edits that branch, and
//! that request must keep reading the working copy. So the header is the only
//! switch, and everything here is a no-op without it.
//!
//! With it, the request is pinned to the revision only when all three hold:
//! the caller may preview (`WorkspacePreviewer`, staff: the [`MayPreview`]
//! check the caller passes in); the revision is a
//! ready `staging`/`main` revision of THIS workspace whose compiled config the
//! runtime can load (`oxy_compile::servability::check_pinnable`); and a **live
//! preview** of this workspace is at the revision's commit
//! ([`previewed_at`]). The last is what makes deleting a preview, or
//! refreshing it past a commit, end that revision's life as a preview — even
//! when the revision itself survives because an app build pins it or a run
//! still reads it. Any miss leaves the request exactly as it would have been
//! without the header.

use std::future::Future;
use std::pin::Pin;

use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Request, Response};
use entity::workspace_previews::{Column, Entity};
use sea_orm::{ColumnTrait, ConnectionTrait, DbErr, EntityTrait, PaginatorTrait, QueryFilter};
use uuid::Uuid;

/// Whether the caller may preview: the staff check the pin consults.
///
/// Production passes one function, `preview_pin_authz::may_preview` (the
/// `WorkspacePreviewer` decision, asked through the authorization port). It is
/// a parameter so the rule stays free of the authz plumbing; it is a
/// function, not a precomputed bool, so the check (which reads, and memoizes
/// into, the request's extensions) runs only on a request that carries a
/// preview header naming a revision, never on every request.
pub type MayPreview = for<'a> fn(&'a mut Parts) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>>;

/// Request header that marks a preview request: the revision to read.
pub const REQUEST_HEADER: &str = "x-oxy-preview-revision";

/// Response header on every response served from a preview:
/// `<branch>@<revision_id>`.
pub const RESPONSE_HEADER: &str = "x-oxy-preview";

/// A request pinned to a preview revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewPin {
    /// The label the response names: the request's `?branch=`, else the branch
    /// the revision was compiled from.
    pub branch: String,
    pub revision_id: Uuid,
}

impl PreviewPin {
    pub fn header_value(&self) -> String {
        format!("{}@{}", self.branch, self.revision_id)
    }

    /// Mark `response` as served from this preview. The branch is
    /// percent-encoded when it is not a legal header value as it stands.
    pub fn stamp<B>(&self, response: &mut Response<B>) {
        let value = HeaderValue::from_str(&self.header_value()).or_else(|_| {
            let encoded = format!("{}@{}", urlencoding::encode(&self.branch), self.revision_id);
            HeaderValue::from_str(&encoded)
        });
        if let Ok(v) = value {
            response.headers_mut().insert(RESPONSE_HEADER, v);
        }
    }
}

/// The revision a request asks to preview, or `None` for an ordinary request
/// (no header, or one that is not a revision id — ignored, not refused).
pub fn requested_revision(headers: &HeaderMap) -> Option<Uuid> {
    let raw = headers.get(REQUEST_HEADER)?.to_str().ok()?;
    Uuid::parse_str(raw.trim()).ok()
}

/// Whether the raw request carries the preview header at all — the cheap check
/// `enforce_role` makes before any database or identity is available.
pub fn has_preview_header(headers: &HeaderMap) -> bool {
    headers.contains_key(REQUEST_HEADER)
}

/// The pin for this request, if it asked for one and may have it.
///
/// Takes the request by value because the staff check reads (and memoizes into)
/// its extensions; hands it back either way. `may_preview` is called only once
/// the request carries a preview header naming a revision, and a `false` ends
/// it there, before any database read.
pub async fn for_request<B>(
    workspace_id: Uuid,
    query_branch: Option<&str>,
    request: Request<B>,
    may_preview: MayPreview,
) -> (Request<B>, Option<PreviewPin>) {
    let Some(revision_id) = requested_revision(request.headers()) else {
        return (request, None);
    };
    let (mut parts, body) = request.into_parts();
    let may_preview = may_preview(&mut parts).await;
    let request = Request::from_parts(parts, body);
    if !may_preview {
        tracing::debug!(%workspace_id, %revision_id, "preview header from a caller who may not preview; ignoring it");
        return (request, None);
    }
    let pin = servable_pin(workspace_id, revision_id, query_branch).await;
    (request, pin)
}

/// The pin, when the revision is one this workspace may serve
/// (`check_pinnable`: ready, `staging`/`main`, this workspace's, config loads)
/// and a live preview is at its commit.
async fn servable_pin(
    workspace_id: Uuid,
    revision_id: Uuid,
    query_branch: Option<&str>,
) -> Option<PreviewPin> {
    let db = oxy_platform::db::establish_connection().await.ok()?;
    let rev = match oxy_compile::servability::check_pinnable::<oxy_config::model::Config>(
        &db,
        workspace_id,
        revision_id,
    )
    .await
    {
        Ok(rev) => rev,
        Err(refusal) => {
            tracing::debug!(%workspace_id, %revision_id, %refusal, "preview header names a revision this workspace cannot serve; ignoring it");
            return None;
        }
    };
    match previewed_at(&db, workspace_id, &rev.git_sha).await {
        Ok(true) => {}
        Ok(false) => {
            tracing::debug!(%workspace_id, %revision_id, "preview header names a revision no live preview is at (deleted, or refreshed past); ignoring it");
            return None;
        }
        Err(error) => {
            tracing::warn!(%workspace_id, %revision_id, %error, "previews: could not read the preview registry; ignoring the preview header");
            return None;
        }
    }
    let branch = query_branch
        .filter(|b| !b.is_empty())
        .map(str::to_string)
        .or(rev.branch)
        .unwrap_or_default();
    Some(PreviewPin {
        branch,
        revision_id,
    })
}

/// Whether some live preview of this workspace is at `git_sha` — the one thing
/// that lets the preview pin honour a revision of that commit. A read of
/// `workspace_previews`, whose other reads and writes are `oxy_previews::store`.
pub async fn previewed_at<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    git_sha: &str,
) -> Result<bool, DbErr> {
    Ok(Entity::find()
        .filter(Column::WorkspaceId.eq(workspace_id))
        .filter(Column::GitSha.eq(git_sha))
        .count(db)
        .await?
        > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::{AtomicUsize, Ordering};

    /// How many times a stub check below was asked.
    static ASKED: AtomicUsize = AtomicUsize::new(0);

    fn refuses(_: &mut Parts) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        ASKED.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { false })
    }

    fn request_with(header: Option<&str>) -> Request<()> {
        let mut builder = Request::builder().uri("/api/x");
        if let Some(value) = header {
            builder = builder.header(REQUEST_HEADER, value);
        }
        builder.body(()).unwrap()
    }

    /// The staff check runs only on a request that names a revision: an
    /// ordinary request, or one whose header is not a revision id, is handed
    /// back unpinned without asking it. A refusal pins nothing and reads no
    /// database (`servable_pin` would need one).
    #[tokio::test]
    async fn the_staff_check_runs_only_on_a_preview_request_and_a_refusal_pins_nothing() {
        let ws = Uuid::new_v4();
        let before = ASKED.load(Ordering::SeqCst);

        let (_, pin) = for_request(ws, None, request_with(None), refuses).await;
        assert_eq!(pin, None);
        let (_, pin) = for_request(ws, None, request_with(Some("not-a-uuid")), refuses).await;
        assert_eq!(pin, None);
        assert_eq!(
            ASKED.load(Ordering::SeqCst),
            before,
            "asked without a revision"
        );

        let revision = Uuid::new_v4().to_string();
        let (request, pin) =
            for_request(ws, Some("feat"), request_with(Some(&revision)), refuses).await;
        assert_eq!(pin, None);
        assert_eq!(ASKED.load(Ordering::SeqCst), before + 1);
        // The request comes back intact, header included.
        assert_eq!(
            requested_revision(request.headers()).map(|r| r.to_string()),
            Some(revision)
        );
    }

    fn headers(value: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(REQUEST_HEADER, HeaderValue::from_str(value).unwrap());
        h
    }

    #[test]
    fn no_header_is_an_ordinary_request() {
        assert_eq!(requested_revision(&HeaderMap::new()), None);
        assert!(!has_preview_header(&HeaderMap::new()));
    }

    #[test]
    fn the_header_names_a_revision_id_and_nothing_else() {
        let id = Uuid::new_v4();
        assert_eq!(requested_revision(&headers(&id.to_string())), Some(id));
        assert_eq!(
            requested_revision(&headers(&format!(" {id} "))),
            Some(id),
            "surrounding whitespace is not a different revision"
        );
        for junk in ["feat/x", "", "latest", "0"] {
            assert_eq!(requested_revision(&headers(junk)), None, "{junk:?}");
        }
    }

    #[test]
    fn the_response_header_names_branch_and_revision() {
        let pin = PreviewPin {
            branch: "feat/x".into(),
            revision_id: Uuid::nil(),
        };
        let mut resp = Response::new(());
        pin.stamp(&mut resp);
        assert_eq!(
            resp.headers().get(RESPONSE_HEADER).unwrap(),
            "feat/x@00000000-0000-0000-0000-000000000000"
        );
    }

    #[test]
    fn a_branch_that_is_not_a_legal_header_value_is_percent_encoded() {
        let pin = PreviewPin {
            branch: "feat/\u{1}bell".into(),
            revision_id: Uuid::nil(),
        };
        let mut resp = Response::new(());
        pin.stamp(&mut resp);
        assert_eq!(
            resp.headers().get(RESPONSE_HEADER).unwrap(),
            "feat%2F%01bell@00000000-0000-0000-0000-000000000000"
        );
    }
}
