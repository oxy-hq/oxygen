//! The caller's resolved workspace role, as a handler takes it.
//!
//! `EffectiveWorkspaceRole` (`contracts_authz`) is a plain request-extension key:
//! the workspace middleware and the local-mode context write it, the role guards
//! read it. It names no web framework, so the authority crates stay free of
//! `axum`. A handler that wants the role as a parameter takes this newtype, which
//! reads that one extension.

use std::convert::Infallible;
use std::future::Future;

use axum::extract::{FromRequestParts, OptionalFromRequestParts};
use axum::http::StatusCode;
use axum::http::request::Parts;
use contracts_authz::{EffectiveWorkspaceRole, WorkspaceRole};

/// The resolved workspace role for the current user, read from the
/// [`EffectiveWorkspaceRole`] extension. A handler on a tree the workspace
/// middleware does not wrap is answered 500, as it always was.
#[derive(Clone, Debug)]
pub struct WorkspaceRoleExtractor(pub WorkspaceRole);

impl<S> FromRequestParts<S> for WorkspaceRoleExtractor
where
    S: Send + Sync,
{
    type Rejection = StatusCode;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let result = parts
            .extensions
            .get::<EffectiveWorkspaceRole>()
            .map(|EffectiveWorkspaceRole(role)| WorkspaceRoleExtractor(role.clone()))
            .ok_or(StatusCode::INTERNAL_SERVER_ERROR);

        async move { result }
    }
}

/// Local mode doesn't attach an `EffectiveWorkspaceRole`, so handlers that work
/// in both modes read it as `Option<WorkspaceRoleExtractor>`.
impl<S> OptionalFromRequestParts<S> for WorkspaceRoleExtractor
where
    S: Send + Sync,
{
    type Rejection = Infallible;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Option<Self>, Self::Rejection>> + Send {
        let result = parts
            .extensions
            .get::<EffectiveWorkspaceRole>()
            .map(|EffectiveWorkspaceRole(role)| WorkspaceRoleExtractor(role.clone()));
        async move { Ok(result) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;

    fn parts_with(role: Option<WorkspaceRole>) -> Parts {
        let mut req = Request::new(());
        if let Some(role) = role {
            req.extensions_mut().insert(EffectiveWorkspaceRole(role));
        }
        req.into_parts().0
    }

    #[tokio::test]
    async fn reads_the_role_the_middleware_left() {
        let mut parts = parts_with(Some(WorkspaceRole::Admin));
        let got =
            <WorkspaceRoleExtractor as FromRequestParts<()>>::from_request_parts(&mut parts, &())
                .await
                .expect("role present");
        assert_eq!(got.0, WorkspaceRole::Admin);
    }

    #[tokio::test]
    async fn missing_role_is_a_bare_500() {
        let mut parts = parts_with(None);
        let got =
            <WorkspaceRoleExtractor as FromRequestParts<()>>::from_request_parts(&mut parts, &())
                .await;
        assert_eq!(got.err(), Some(StatusCode::INTERNAL_SERVER_ERROR));
    }

    #[tokio::test]
    async fn optional_is_none_without_the_extension_and_some_with_it() {
        let mut none = parts_with(None);
        let got = <WorkspaceRoleExtractor as OptionalFromRequestParts<()>>::from_request_parts(
            &mut none,
            &(),
        )
        .await
        .unwrap();
        assert!(got.is_none());

        let mut some = parts_with(Some(WorkspaceRole::Viewer));
        let got = <WorkspaceRoleExtractor as OptionalFromRequestParts<()>>::from_request_parts(
            &mut some,
            &(),
        )
        .await
        .unwrap();
        assert_eq!(got.map(|r| r.0), Some(WorkspaceRole::Viewer));
    }
}
