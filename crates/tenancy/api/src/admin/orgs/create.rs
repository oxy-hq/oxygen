//! `POST /admin/orgs`.

use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_platform::db::establish_connection;
use sea_orm::DatabaseConnection;

use super::dto::{AdminCreateOrgBody, AdminCreateOrgResponse, AdminOrgMeta};
use super::provision::{NewOrg, PendingInvite, ProvisionError, ProvisionedOrg, provision_org};
use super::support::internal;
use crate::organizations::send_invitation_email;

impl From<ProvisionError> for StatusCode {
    fn from(e: ProvisionError) -> Self {
        match e {
            ProvisionError::Unprocessable => StatusCode::UNPROCESSABLE_ENTITY,
            ProvisionError::Conflict => StatusCode::CONFLICT,
            ProvisionError::Db(e) => internal(e),
        }
    }
}

impl From<ProvisionedOrg> for AdminCreateOrgResponse {
    fn from(p: ProvisionedOrg) -> Self {
        let owner_status = p.owner_status().to_string();
        let seeded = p.seeded;
        let owner_email = p.owner_email;
        let org = p.org;
        AdminCreateOrgResponse {
            org: AdminOrgMeta {
                id: org.id,
                name: org.name,
                slug: org.slug,
                created_at: org.created_at.to_rfc3339(),
                // A fresh org has one member iff we seeded an existing owner.
                member_count: if seeded { 1 } else { 0 },
                workspace_count: 0,
                // `owner_email` on the meta row reflects the Owner *member*; an
                // invited (not-yet-accepted) owner isn't a member yet.
                owner_email: seeded.then(|| owner_email.clone()),
                partner: None,
                is_partner: false,
            },
            owner_status,
            owner_email,
        }
    }
}

/// POST /admin/orgs — create an organization and onboard its owner in one step.
///
/// If `owner_email` is a known user they are seeded as `Owner`; otherwise an
/// `Owner`-role invitation is created and emailed (7-day expiry). The org is
/// created with no workspace: it gets one when its repository is connected
/// (`POST /orgs/{org_id}/onboarding/github`). Until then the org lands on its
/// setup screen. Postgres only, so any replica serves it.
///
/// Requires [`Action::PlatformOrgCreate`] (`Cap::CreateOrgs`), not merely the router's
/// broader `PlatformOrgs` gate: creating a tenant and being able to administer one are
/// different powers, and the partner tier already draws that line. Today every role that
/// reaches this router holds both, so the check is inert — but an inert check that is
/// actually wired stays true when a role is added; a documented one that isn't wired is
/// just a comment.
///
/// Thin transport: authorize → [`provision_org`] → email the invitation → serialize.
pub async fn create_org(
    AuthenticatedUserExtractor(actor): AuthenticatedUserExtractor,
    headers: HeaderMap,
    Json(body): Json<AdminCreateOrgBody>,
) -> Result<Json<AdminCreateOrgResponse>, StatusCode> {
    let db = establish_connection().await.map_err(internal)?;
    ensure_may_create_orgs(&db, &oxy_access::Caller::from_user(&actor)).await?;

    let request = NewOrg {
        name: body.name,
        slug: body.slug,
        owner_email: body.owner_email,
    };
    let provisioned = provision_org(&db, request, actor.id).await?;

    // Post-commit: email the Owner invitation in the background (the row +
    // token are already the source of truth, so a send failure never fails
    // the request). Seeded owners get no email by design.
    if let Some(invite) = provisioned.pending_invite.clone() {
        let inviter = Inviter {
            name: actor.name.clone(),
            // The inviter's ADDRESS, not their display label — this is the
            // reply-to an invitation carries. Empty when the actor has none, which
            // is what `invitation_handlers` passes too; the two paths now agree
            // rather than one of them claiming they do.
            email: actor.email.clone().unwrap_or_default(),
        };
        spawn_owner_invitation(&headers, inviter, invite, provisioned.org.name.clone());
    }

    tracing::info!(
        admin_email = %actor.label(),
        target_id = %provisioned.org.id,
        action = "create_org",
        owner_status = provisioned.owner_status(),
        "admin tenant action"
    );
    Ok(Json(provisioned.into()))
}

/// The platform-standing check behind `create_org`.
///
/// `load_platform_facts` returns `None` ONLY on a DbErr — `Ok(None)` (a real
/// non-staff caller) still yields `Some(facts)`. So an unreadable grant must be a
/// 500, not a 403: the same rule `AdminScope` and `split_by_scope` settled
/// in this change. Answering "you don't have permission" to a database blip is
/// both wrong and unactionable, and two call sites disagreeing about it is the
/// drift the helper split was meant to end.
async fn ensure_may_create_orgs(
    db: &DatabaseConnection,
    caller: &oxy_access::Caller,
) -> Result<(), StatusCode> {
    let Some(facts) = oxy_access::loader::load_platform_facts(db, caller).await else {
        tracing::error!(
            target: "authz",
            "platform facts unreadable on create_org — refusing"
        );
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    };
    if !oxy_authz::allows(
        &facts,
        oxy_authz::Action::PlatformOrgCreate,
        &oxy_authz::Resource::platform(),
    ) {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}

/// Who the invitation says it is from.
struct Inviter {
    name: String,
    email: String,
}

fn spawn_owner_invitation(
    headers: &HeaderMap,
    inviter: Inviter,
    invite: PendingInvite,
    org_name: String,
) {
    let base_url = oxy_host_dispatch::link_base::extract_link_base_for_authenticated_request(
        headers,
        oxy_surface_core::session::is_request_secure(headers),
    );
    tokio::spawn(async move {
        if let Err(e) = send_invitation_email(
            &invite.to_email,
            &invite.token,
            &base_url,
            &inviter.name,
            &inviter.email,
            &org_name,
        )
        .await
        {
            tracing::error!("admin create_org: owner invitation email failed: {e}");
        }
    });
}
