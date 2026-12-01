//! [`CompileChecker`]: the guard on the staging compile routes
//! (`POST /{workspace_id}/compile/staging`, `GET …/compile/staging/status`).
//!
//! Before it, both routes took [`WorkspaceEditor`](crate::role_guards::WorkspaceEditor).
//! A person still needs exactly that here — a workspace role above Viewer — and the
//! model's `Action::CompileCheck` adds the one caller the customer CI gate needs: the
//! org's service account acting through a CI run token, whose trust policy grants it
//! no more than `viewer` on the workspace. It may check a branch compiles and nothing
//! else; every other workspace guard still refuses it (open question 2 of
//! `internal-docs/oxy-cli-to-oxyc.md`, decided 2026-11-21).

use axum::extract::{FromRef, FromRequestParts};
use axum::http::StatusCode;
use axum::http::request::Parts;
use entity::platform_db::PlatformDb;
use entity::workspace_members::WorkspaceRole;
use oxy_shared::errors::OxyError;
use std::future::Future;

use crate::{Action, Caller, PlatformDatabase, Resource, enforce, request_facts};
use contracts_authz::workspace_role::EffectiveWorkspaceRole;

const LABEL: &str = "guard.compile_check";

/// Caller may queue a staging compile of a branch and read where it stands.
///
/// The decision is `existing_allow && allows(CompileCheck)`. `existing_allow` is the
/// shipped check: [`WorkspaceEditor`](crate::role_guards::WorkspaceEditor)'s term
/// (a role above Viewer) OR the request being the workspace org's service account
/// through a CI run token ([`Caller::is_ci_run`](contracts_authz::Caller::is_ci_run)).
///
/// **The account term fails closed.** When the facts cannot be read, a role guard
/// defers to its shipped check — but the account term has no shipped check behind it
/// (it is new with this action), so with unknown facts only the editor term counts.
#[derive(Debug)]
pub struct CompileChecker(pub WorkspaceRole);

impl<S> FromRequestParts<S> for CompileChecker
where
    S: Send + Sync,
    PlatformDatabase: FromRef<S>,
{
    type Rejection = StatusCode;

    fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let platform = PlatformDatabase::from_ref(state);
        async move { verdict(parts, &*platform).await.map(CompileChecker) }
    }
}

async fn verdict(
    parts: &mut Parts,
    platform: &dyn PlatformDb<Error = OxyError>,
) -> Result<WorkspaceRole, StatusCode> {
    let Some(EffectiveWorkspaceRole(role)) =
        parts.extensions.get::<EffectiveWorkspaceRole>().cloned()
    else {
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    };
    let editor = role > WorkspaceRole::Viewer;
    let workspace = parts
        .extensions
        .get::<entity::workspaces::Model>()
        .and_then(|ws| ws.org_id.map(|org_id| (ws.id, org_id)));
    let allowed = match workspace {
        Some((workspace_id, org_id)) => {
            let ci_account = Caller::from_extensions(&parts.extensions).is_some_and(|caller| {
                caller.is_ci_run() && caller.account_role_in(org_id).is_some()
            });
            match request_facts(parts, platform).await {
                Ok(Some(facts)) => enforce(
                    LABEL,
                    &facts,
                    Action::CompileCheck,
                    &Resource::workspace(workspace_id, org_id),
                    editor || ci_account,
                ),
                // Unknown facts, or no connection to read them: defer to the check
                // that shipped — the editor's — as this guard always did.
                Ok(None) | Err(_) => editor,
            }
        }
        // No org to decide in: the editor's term alone, as `WorkspaceEditor` does.
        None => editor,
    };
    if allowed {
        Ok(role)
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

#[cfg(test)]
#[path = "compile_check_guard_tests.rs"]
mod tests;
