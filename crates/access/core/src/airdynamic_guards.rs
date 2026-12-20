//! The guards on a workspace's Airdynamic routes: [`AirdynamicReader`],
//! [`AirdynamicRecorder`] and [`AirdynamicRescorer`], named from `role_guards`.
//!
//! The routes mount on the workspace tree, so each guard reads the workspace
//! middleware's `EffectiveWorkspaceRole` and `workspaces::Model` extensions, like
//! the experiment guards. Recording and rescoring share their verdicts with
//! [`ExperimentPricer`] and [`ExperimentAbortGuard`]; reading adds the one verdict
//! those had no use for, [`reader_verdict`].
//!
//! [`ExperimentPricer`]: crate::role_guards::ExperimentPricer
//! [`ExperimentAbortGuard`]: crate::role_guards::ExperimentAbortGuard

use axum::extract::{FromRef, FromRequestParts};
use axum::http::StatusCode;
use axum::http::request::Parts;
use entity::platform_db::PlatformDb;
use oxy_authz::workspace_role::EffectiveWorkspaceRole;
use oxy_authz::{Enforce, WorkspaceRole};
use oxy_shared::errors::OxyError;
use std::future::Future;

use crate::PlatformDatabase;
use crate::role_guards::{admin_verdict, contributor_verdict};

/// The verdict a workspace-reader guard gives: the workspace middleware's
/// admission as the legacy term, the model's answer for `action` over the
/// workspace on top.
///
/// Reading needs no role above Viewer, so the role alone states no check: every
/// role passes it. The check that ships in front of these routes is the
/// middleware's admission itself, and it leaves its evidence behind: the org
/// membership it attached, a real `org_members` row or the one it synthesizes
/// for a live assume-role session (`resolve_effective_role`). The legacy term is
/// that the membership is there and is in THIS workspace's org. It is evaluated,
/// not assumed, so the model may only subtract from it and the differential has
/// a shipped term to difference against (`differential_airdynamic.rs`).
/// With no org (single-workspace local mode) the org model does not apply and
/// the middleware's role is the whole admission, as in the other verdicts.
async fn reader_verdict(
    parts: &mut Parts,
    platform: &dyn PlatformDb<Error = OxyError>,
    label: &'static str,
    action: crate::Action,
) -> Result<WorkspaceRole, StatusCode> {
    let Some(EffectiveWorkspaceRole(role)) =
        parts.extensions.get::<EffectiveWorkspaceRole>().cloned()
    else {
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    };
    let workspace = parts
        .extensions
        .get::<entity::workspaces::Model>()
        .and_then(|ws| ws.org_id.map(|org_id| (ws.id, org_id)));
    let Some((workspace_id, org_id)) = workspace else {
        // No org to decide in: the middleware gave a role, and that is all
        // local mode asks.
        return Ok(role);
    };
    let admitted = parts
        .extensions
        .get::<entity::org_members::Model>()
        .is_some_and(|membership| membership.org_id == org_id);
    let allowed = crate::enforce_guard(
        parts,
        platform,
        Enforce {
            label,
            action,
            resource: crate::Resource::workspace(workspace_id, org_id),
            existing_allow: admitted,
        },
    )
    .await;
    if allowed {
        Ok(role)
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

/// Caller may read the workspace's Airdynamic model (`Action::AirdynamicRead`,
/// the `Read` ring): any workspace role, Viewer included, that the model still
/// places in the workspace's org.
#[derive(Debug)]
pub struct AirdynamicReader(pub WorkspaceRole);

impl<S> FromRequestParts<S> for AirdynamicReader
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
        async move {
            reader_verdict(
                parts,
                &*platform,
                "guard.airdynamic_read",
                crate::Action::AirdynamicRead,
            )
            .await
            .map(AirdynamicReader)
        }
    }
}

/// Caller may record an event or outcome into the Airdynamic model. The same
/// standing as `WorkspaceEditor` — anyone above Viewer — under its own action
/// (`Action::AirdynamicRecord`, the `WorkspaceEdit` ring).
#[derive(Debug)]
pub struct AirdynamicRecorder(pub WorkspaceRole);

impl<S> FromRequestParts<S> for AirdynamicRecorder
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
        async move {
            contributor_verdict(
                parts,
                &*platform,
                "guard.airdynamic_record",
                crate::Action::AirdynamicRecord,
            )
            .await
            .map(AirdynamicRecorder)
        }
    }
}

/// Caller may rescore the workspace's Airdynamic worlds. The same standing as
/// `WorkspaceAdmin` — effective workspace Owner or Admin — under its own action
/// (`Action::AirdynamicRescore`, the `WorkspaceAdmin` ring).
#[derive(Debug)]
pub struct AirdynamicRescorer(pub WorkspaceRole);

impl<S> FromRequestParts<S> for AirdynamicRescorer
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
        async move {
            admin_verdict(
                parts,
                &*platform,
                "guard.airdynamic_rescore",
                crate::Action::AirdynamicRescore,
            )
            .await
            .map(AirdynamicRescorer)
        }
    }
}

#[cfg(test)]
#[path = "airdynamic_guards_tests.rs"]
mod tests;
