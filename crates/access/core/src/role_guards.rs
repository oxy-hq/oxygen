//! Typed role-guard extractors. Each guard reads an upstream extension
//! populated by `org_middleware` / `workspace_middleware` and fails extraction with `403 FORBIDDEN`
//! if the caller's role is insufficient.
//!
//! Using a guard type as a handler parameter is the check — it cannot be
//! forgotten. Handlers that need the full context can destructure:
//!
//! ```ignore
//! pub async fn delete_org(OrgOwner(ctx): OrgOwner) { ... }
//! pub async fn force_push(_: WorkspaceAdmin) { ... }
//! ```
//!
//! The guards assume the relevant middleware has already inserted the
//! extension; missing extensions yield `500` (a wiring bug, not a caller
//! error).

use axum::extract::{FromRef, FromRequestParts};
use axum::http::StatusCode;
use axum::http::request::Parts;
use entity::platform_db::PlatformDb;
use oxy_authz::{OrgRole, WorkspaceRole};
use oxy_shared::errors::OxyError;
use std::future::Future;
use std::marker::PhantomData;

use crate::PlatformDatabase;

use oxy_authz::Enforce;
use oxy_authz::org_context::OrgContext;
use oxy_authz::workspace_role::EffectiveWorkspaceRole;
// The guards call `authz::enforce_guard(..)` / `authz::Action` / `authz::Resource`.
// In `oxy-app` `authz` was `crate::server::authz`; here that surface IS this crate's
// root (`enforce_guard` is defined in lib.rs; `Action`/`Resource` come from the
// `pub use oxy_authz::*`). Aliasing keeps every call site below byte-identical.
use crate as authz;

/// Caller is the Org Owner. Only Owners pass; Admins and Members are rejected.
#[derive(Debug)]
pub struct OrgOwner(pub OrgContext);

impl<S> FromRequestParts<S> for OrgOwner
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
            let Some(ctx) = parts.extensions.get::<OrgContext>().cloned() else {
                return Err(StatusCode::INTERNAL_SERVER_ERROR);
            };
            let legacy = ctx.membership.role == OrgRole::Owner;
            let allowed = authz::enforce_guard(
                parts,
                &*platform,
                Enforce {
                    label: "guard.org_owner",
                    action: authz::Action::OrgOwnerManage,
                    resource: authz::Resource::org(ctx.org.id),
                    existing_allow: legacy,
                },
            )
            .await;
            if allowed {
                Ok(OrgOwner(ctx))
            } else {
                Err(StatusCode::FORBIDDEN)
            }
        }
    }
}

/// Caller is an Org Owner or Admin.
#[derive(Debug)]
pub struct OrgAdmin(pub OrgContext);

impl<S> FromRequestParts<S> for OrgAdmin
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
        // Enforce the whole OrgAdmin ring at its choke point — MemberSetRole is a
        // representative action of that ring.
        async move {
            org_admin(
                parts,
                &*platform,
                ORG_ADMIN_LABEL,
                authz::Action::MemberSetRole,
            )
            .await
            .map(OrgAdmin)
        }
    }
}

const ORG_ADMIN_LABEL: &str = "guard.org_admin";

impl OrgAdmin {
    /// The same door for a request whose org is **not in its path** — a
    /// per-user route that was handed the org in a query, a body or a signed
    /// OAuth `state`, where `org_middleware` never ran and no guard can.
    ///
    /// `ctx` is that org resolved the way `org_middleware` resolves one
    /// (`oxy_access::org_context::resolve_org_context`). The decision is this guard's
    /// own — same label, same action, same shipped check — taken through
    /// [`crate::enforce_for`], which is the call for a site holding a DB handle
    /// and the [`Caller`](crate::Caller) rather than the request's parts.
    pub async fn of(
        db: &sea_orm::DatabaseConnection,
        caller: &crate::Caller,
        ctx: OrgContext,
    ) -> Result<Self, StatusCode> {
        let resource = authz::Resource::org(ctx.org.id);
        let allowed = authz::enforce_for(
            db,
            caller,
            ORG_ADMIN_LABEL,
            authz::Action::MemberSetRole,
            resource,
            is_officer(&ctx),
        )
        .await;
        if allowed {
            Ok(OrgAdmin(ctx))
        } else {
            Err(StatusCode::FORBIDDEN)
        }
    }
}

/// The shipped org-admin check, the `existing_allow` of the OrgAdmin ring: the
/// request's org role is Owner or Admin.
fn is_officer(ctx: &OrgContext) -> bool {
    matches!(ctx.membership.role, OrgRole::Owner | OrgRole::Admin)
}

/// The org-admin choke point for one named action: the shipped check (the
/// request's org role is Owner or Admin) AND the model's verdict on `action`.
async fn org_admin(
    parts: &mut Parts,
    platform: &dyn PlatformDb<Error = OxyError>,
    label: &'static str,
    action: authz::Action,
) -> Result<OrgContext, StatusCode> {
    let Some(ctx) = parts.extensions.get::<OrgContext>().cloned() else {
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    };
    let legacy = is_officer(&ctx);
    let resource = authz::Resource::org(ctx.org.id);
    if authz::enforce_guard(
        parts,
        &*platform,
        Enforce {
            label,
            action,
            resource,
            existing_allow: legacy,
        },
    )
    .await
    {
        Ok(ctx)
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

/// An action that sits on the org-admin ring and wants to be **named** in the
/// decision, rather than riding [`OrgAdmin`]'s representative `MemberSetRole`.
/// The differential tests pin each such action to this guard's oracle.
pub trait OrgAdminAction {
    /// The `authz` log label of the guard.
    const LABEL: &'static str;
    const ACTION: authz::Action;
}

/// Caller is an Org Owner or Admin, decided on `A`'s own action. Same door as
/// [`OrgAdmin`] — the same shipped check beside the model — so a surface gets
/// its own line in the `authz` log and its own differential case without a
/// hand-written role match.
pub struct OrgAdminFor<A>(pub OrgContext, pub PhantomData<A>);

impl<S, A> FromRequestParts<S> for OrgAdminFor<A>
where
    S: Send + Sync,
    PlatformDatabase: FromRef<S>,
    A: OrgAdminAction,
{
    type Rejection = StatusCode;

    fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let platform = PlatformDatabase::from_ref(state);
        async move {
            org_admin(parts, &*platform, A::LABEL, A::ACTION)
                .await
                .map(|ctx| OrgAdminFor(ctx, PhantomData))
        }
    }
}

impl<A: OrgAdminAction> OrgAdminFor<A> {
    /// This door for a request whose org is **not in its path**, as
    /// [`OrgAdmin::of`] is [`OrgAdmin`]'s: `ctx` is the org resolved the way
    /// `org_middleware` resolves one (`org_context::resolve_org_context`),
    /// and the decision is the guard's own — `A`'s label and action, the same
    /// shipped check — taken through [`crate::enforce_for`].
    pub async fn of(
        db: &sea_orm::DatabaseConnection,
        caller: &crate::Caller,
        ctx: OrgContext,
    ) -> Result<Self, StatusCode> {
        let resource = authz::Resource::org(ctx.org.id);
        let allowed =
            authz::enforce_for(db, caller, A::LABEL, A::ACTION, resource, is_officer(&ctx)).await;
        if allowed {
            Ok(OrgAdminFor(ctx, PhantomData))
        } else {
            Err(StatusCode::FORBIDDEN)
        }
    }
}

/// Caller is an Org Admin **on this org for real** — Global Owner / Global
/// Admin synthetic-Owner memberships are explicitly rejected. Use for
/// surfaces that must never be exposed via the cross-tenant operator
/// fallback in [`super::org_context`] — billing (Stripe portal, invoices,
/// checkout), per-org admin-promotion changes, anything else where the
/// distinction between "Oxy operator" and "tenant officer" matters.
///
/// The reasoning is captured in `product-context.md` under
/// "Roles & permissions": Global Admins are intentionally barred from
/// billing and from the admin promotion/demotion surface. Most tenant
/// admin actions remain reachable through `OrgAdmin`.
#[derive(Debug)]
pub struct OrgAdminStrict(pub OrgContext);

impl<S> FromRequestParts<S> for OrgAdminStrict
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
            let Some(ctx) = parts.extensions.get::<OrgContext>().cloned() else {
                return Err(StatusCode::INTERNAL_SERVER_ERROR);
            };
            // Real owner/admin only — the global-operator override is rejected.
            let legacy = !ctx.is_global_override
                && matches!(ctx.membership.role, OrgRole::Owner | OrgRole::Admin);
            // OrgBilling is the OrgAdminStrict ring (admin_orgs only, no override).
            let allowed = authz::enforce_guard(
                parts,
                &*platform,
                Enforce {
                    label: "guard.org_admin_strict",
                    action: authz::Action::OrgBilling,
                    resource: authz::Resource::org(ctx.org.id),
                    existing_allow: legacy,
                },
            )
            .await;
            if allowed {
                Ok(OrgAdminStrict(ctx))
            } else {
                Err(StatusCode::FORBIDDEN)
            }
        }
    }
}

/// Same shape as [`super::org_context::OrgContextExtractor`] but rejects the
/// synthetic-Owner override path. Use when a member-readable surface must
/// not be visible across tenants via the operator fallback — currently the
/// billing-status banner and the checkout-session verifier. Pair with
/// [`OrgAdminStrict`] for mutating billing routes.
#[derive(Debug)]
pub struct OrgMemberStrict(pub OrgContext);

impl<S> FromRequestParts<S> for OrgMemberStrict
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
            let Some(ctx) = parts.extensions.get::<OrgContext>().cloned() else {
                return Err(StatusCode::INTERNAL_SERVER_ERROR);
            };
            // Any real member — the cross-tenant override is rejected.
            let legacy = !ctx.is_global_override;
            let allowed = authz::enforce_guard(
                parts,
                &*platform,
                Enforce {
                    label: "guard.org_member_strict",
                    action: authz::Action::OrgReadStrict,
                    resource: authz::Resource::org(ctx.org.id),
                    existing_allow: legacy,
                },
            )
            .await;
            if allowed {
                Ok(OrgMemberStrict(ctx))
            } else {
                Err(StatusCode::FORBIDDEN)
            }
        }
    }
}

/// Caller's effective workspace role is Owner or Admin.
/// Use for destructive or settings-changing workspace actions.
#[derive(Debug)]
pub struct WorkspaceAdmin(pub WorkspaceRole);

impl<S> FromRequestParts<S> for WorkspaceAdmin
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
                "guard.workspace_admin",
                authz::Action::WorkspaceManage,
            )
            .await
            .map(WorkspaceAdmin)
        }
    }
}

/// Caller may abort an experiment run. Same authority as [`WorkspaceAdmin`] — an
/// abort runs the lever's `off` automation, and running a stored automation by
/// hand (schedule Run-now) takes `WorkspaceAdmin` — but decided through its own
/// action so the authz log attributes it.
#[derive(Debug)]
pub struct ExperimentAbortGuard(pub WorkspaceRole);

impl<S> FromRequestParts<S> for ExperimentAbortGuard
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
                "guard.experiment_abort",
                authz::Action::ExperimentAbort,
            )
            .await
            .map(ExperimentAbortGuard)
        }
    }
}

/// The verdict every workspace-admin guard shares: effective workspace role
/// Owner or Admin as the legacy term, the model's answer for `action` on top. The
/// workspace's org (from the Model the middleware attached) lets the
/// org->workspace hierarchy resolve; with no org (single-workspace local mode)
/// the org model doesn't apply and the legacy verdict stands.
pub(crate) async fn admin_verdict(
    parts: &mut Parts,
    platform: &dyn PlatformDb<Error = OxyError>,
    label: &'static str,
    action: authz::Action,
) -> Result<WorkspaceRole, StatusCode> {
    let Some(EffectiveWorkspaceRole(role)) =
        parts.extensions.get::<EffectiveWorkspaceRole>().cloned()
    else {
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    };
    let legacy = matches!(role, WorkspaceRole::Owner | WorkspaceRole::Admin);
    let allowed = match parts.extensions.get::<entity::workspaces::Model>().cloned() {
        Some(ws) => match ws.org_id {
            Some(org_id) => {
                authz::enforce_guard(
                    parts,
                    &*platform,
                    Enforce {
                        label,
                        action,
                        resource: authz::Resource::workspace(ws.id, org_id),
                        existing_allow: legacy,
                    },
                )
                .await
            }
            None => legacy,
        },
        None => legacy,
    };
    if allowed {
        Ok(role)
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

/// Permission helper for workspace-rename: callers must be Org Owner/Admin
/// OR the user that originally created the workspace. The rule depends on
/// workspace data not present in request extensions, so it can't be a pure
/// typed extractor — keeping it here preserves the "all role checks live
/// in role_guards" convention so future readers can grep one place.
pub fn ensure_org_admin_or_workspace_creator(
    ctx: &OrgContext,
    workspace: &entity::workspaces::Model,
) -> Result<(), (StatusCode, String)> {
    let is_admin = matches!(ctx.membership.role, OrgRole::Owner | OrgRole::Admin);
    let is_creator = workspace.created_by == Some(ctx.membership.user_id);
    if !is_admin && !is_creator {
        return Err((
            StatusCode::FORBIDDEN,
            "Only admins or workspace creator can rename".to_string(),
        ));
    }
    Ok(())
}

/// The verdict every workspace-contributor guard shares: a workspace role above
/// Viewer as the legacy term, the model's answer for `action` on top. The one
/// place the shape lives, so a second guard cannot drift from `WorkspaceEditor`.
pub(crate) async fn contributor_verdict(
    parts: &mut Parts,
    platform: &dyn PlatformDb<Error = OxyError>,
    label: &'static str,
    action: authz::Action,
) -> Result<WorkspaceRole, StatusCode> {
    let Some(EffectiveWorkspaceRole(role)) =
        parts.extensions.get::<EffectiveWorkspaceRole>().cloned()
    else {
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    };
    let legacy = role > WorkspaceRole::Viewer;
    let allowed = match parts.extensions.get::<entity::workspaces::Model>().cloned() {
        Some(ws) => match ws.org_id {
            Some(org_id) => {
                authz::enforce_guard(
                    parts,
                    &*platform,
                    Enforce {
                        label,
                        action,
                        resource: authz::Resource::workspace(ws.id, org_id),
                        existing_allow: legacy,
                    },
                )
                .await
            }
            None => legacy,
        },
        None => legacy,
    };
    if allowed {
        Ok(role)
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

/// Caller can edit workspace contents (Owner/Admin/Member). Rejects Viewer.
/// Use for contributor actions: commit, push, pull, file edit.
#[derive(Debug)]
pub struct WorkspaceEditor(pub WorkspaceRole);

impl<S> FromRequestParts<S> for WorkspaceEditor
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
                "guard.workspace_editor",
                authz::Action::WorkspaceEdit,
            )
            .await
            .map(WorkspaceEditor)
        }
    }
}

// The compile check's guard lives in its own file (this one is long); it is a role
// guard like the rest and is named from here.
pub use crate::compile_check_guard::CompileChecker;
// Airdynamic's three guards, beside it for the same reason.
pub use crate::airdynamic_guards::{AirdynamicReader, AirdynamicRecorder, AirdynamicRescorer};

/// Caller may price an experiment design. Same reach as [`WorkspaceEditor`],
/// its own [`authz::Action`] so the audit trail and the differential say what
/// was asked.
#[derive(Debug)]
pub struct ExperimentPricer(pub WorkspaceRole);

impl<S> FromRequestParts<S> for ExperimentPricer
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
                "guard.experiment_price",
                authz::Action::ExperimentPrice,
            )
            .await
            .map(ExperimentPricer)
        }
    }
}

/// Caller may create an experiment, write a design version, or adopt a priced
/// proposal. The same standing as [`ExperimentPricer`], under its own action.
#[derive(Debug)]
pub struct ExperimentAuthorGuard(pub WorkspaceRole);

impl<S> FromRequestParts<S> for ExperimentAuthorGuard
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
                "guard.experiment_author",
                authz::Action::ExperimentAuthor,
            )
            .await
            .map(ExperimentAuthorGuard)
        }
    }
}

/// Caller may register a design version as the experiment's run. The same
/// standing as [`ExperimentAbortGuard`] — workspace Owner/Admin.
#[derive(Debug)]
pub struct ExperimentRegisterGuard(pub WorkspaceRole);

impl<S> FromRequestParts<S> for ExperimentRegisterGuard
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
                "guard.experiment_register",
                authz::Action::ExperimentRegister,
            )
            .await
            .map(ExperimentRegisterGuard)
        }
    }
}

/// Caller may apply an experiment's proposed coefficient as a branch. The same
/// standing as [`WorkspaceEditor`] — anyone above Viewer — decided under its own
/// action id (`Action::ExperimentApplyWriteBack`, on the `WorkspaceEdit` ring).
#[derive(Debug)]
pub struct ExperimentWriteBackApplier(pub WorkspaceRole);

impl<S> FromRequestParts<S> for ExperimentWriteBackApplier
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
                "guard.experiment_apply_write_back",
                authz::Action::ExperimentApplyWriteBack,
            )
            .await
            .map(ExperimentWriteBackApplier)
        }
    }
}

/// Caller may create, refresh, delete or open a workspace **preview**: Oxy staff
/// whose grant carries `OperatePlatform` over the workspace's org
/// (`Action::WorkspacePreview`). Customers never do — they don't build or change
/// workspaces; Oxy does.
///
/// Runs behind the workspace middleware, so the caller already reached this
/// workspace (a real membership, or staff with a live assume session); this adds
/// the staff half on top.
#[derive(Debug)]
pub struct WorkspacePreviewer;

impl<S> FromRequestParts<S> for WorkspacePreviewer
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
            if parts
                .extensions
                .get::<entity::workspaces::Model>()
                .is_none()
            {
                return Err(StatusCode::INTERNAL_SERVER_ERROR);
            }
            if may_preview(parts, &*platform).await {
                Ok(WorkspacePreviewer)
            } else {
                Err(StatusCode::FORBIDDEN)
            }
        }
    }
}

/// Caller may create a workspace in this org (`Action::WorkspaceProvision`): an
/// org owner or admin **and** Oxy staff whose grant carries `OperatePlatform` over
/// the org. A customer's own org admin is the first half only and is refused;
/// customers do not build, Oxy sets their workspaces up.
///
/// Both halves are asked, in this order: the org-admin door first (an operator
/// acting as a tenant clears it with the synthetic Owner role, so staff who are
/// not members still pass), then the staff ring.
#[derive(Debug)]
pub struct OrgWorkspaceProvisioner(pub OrgContext);

impl<S> FromRequestParts<S> for OrgWorkspaceProvisioner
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
            let ctx = org_admin(
                parts,
                &*platform,
                ORG_ADMIN_LABEL,
                authz::Action::MemberSetRole,
            )
            .await?;
            if may_provision(parts, &*platform, &ctx).await {
                Ok(OrgWorkspaceProvisioner(ctx))
            } else {
                Err(StatusCode::FORBIDDEN)
            }
        }
    }
}

/// The staff half of [`OrgWorkspaceProvisioner`]. `existing_allow` is the shipped
/// staff door (what the `/admin` console grants today); the ring subtracts an App
/// Operator and a grant whose scope does not reach this org, as for previews.
async fn may_provision(
    parts: &mut Parts,
    platform: &dyn PlatformDb<Error = OxyError>,
    ctx: &OrgContext,
) -> bool {
    let Some(caller) = crate::Caller::from_extensions(&parts.extensions) else {
        return false;
    };
    let legacy = match crate::platform_db::connect(platform).await {
        Ok(db) => crate::globals::platform_standing(&db, &caller)
            .await
            .is_staff(),
        // No database, no standing we can vouch for: creation fails closed.
        Err(_) => false,
    };
    authz::enforce_guard(
        parts,
        &*platform,
        Enforce {
            label: "guard.org_workspace_provisioner",
            action: authz::Action::WorkspaceProvision,
            resource: authz::Resource::org(ctx.org.id),
            existing_allow: legacy,
        },
    )
    .await
}

/// The [`WorkspacePreviewer`] decision as a boolean, for the request middleware
/// that decides whether to honour a `?branch=` preview pin. One function, so the
/// API and the pin can never disagree about who may preview. The decision is
/// `preview_guard::may_preview_in`, over the request's extensions.
pub async fn may_preview(parts: &mut Parts, platform: &dyn PlatformDb<Error = OxyError>) -> bool {
    crate::preview_guard::may_preview_in(&mut parts.extensions, platform).await
}

#[cfg(test)]
#[path = "role_guards_tests.rs"]
mod tests;
