use axum::extract::Json;
use axum::http::StatusCode;
use chrono::Utc;
use entity::org_members;
use entity::organizations;
use entity::prelude::*;
use entity::workspaces;
use oxy_auth::extractor::AuthenticatedUserExtractor;
use oxy_platform::db::establish_connection;
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, EntityTrait, QueryFilter, QuerySelect,
    TransactionTrait,
};
use uuid::Uuid;

use oxy_server_authz::org_context::OrgContextExtractor;
use oxy_server_authz::role_guards::{OrgAdmin, OrgOwner};

use super::dto::*;
use super::ops::*;

// Organization CRUD
//
// There is no `POST /orgs`. Customers do not create organizations: Oxy staff
// onboard them through `POST /admin/orgs` and partners through
// `POST /partners/{id}/orgs`. A new org has no workspace until its GitHub
// import creates one, so it lands on its setup screen until then.

/// GET /orgs
/// Every organization the caller can reach.
///
/// The first call in most sessions: it turns "the customer" into the org UUID
/// every other endpoint wants. Includes orgs reached through a live
/// assume-role session, not only direct memberships.
#[utoipa::path(
    method(get),
    path = "/orgs",
    responses(
        (status = OK, description = "Organizations the caller is a member of, or is acting as", body = Vec<OrgResponse>, content_type = "application/json")
    ),
    security(
        ("BearerAuth" = [])
    )
)]
pub async fn list_orgs(
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
) -> Result<Json<Vec<OrgResponse>>, StatusCode> {
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("DB connection error: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;

    let mut memberships = OrgMembers::find()
        .filter(org_members::Column::UserId.eq(user.id))
        .all(&db)
        .await
        .map_err(|e| {
            tracing::error!("Failed to query memberships: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;

    // A service account has no `org_members` row — that is what keeps it out
    // of seats and member lists — so the read above never finds the one org it
    // stands in. Its standing is its own row (API-tokens design §3.3), carried
    // by the credential: an account's token, and the `ci` token a trust policy
    // minted for it, list that org at the role the account holds. Without it
    // they listed nothing, and `oxyc --org <slug>` could not resolve the org
    // the token was minted for.
    let caller = oxy_server_authz::Caller::from_user(&user);
    if let Some(standing) = caller.account_standing()
        && let Some(membership) =
            oxy_server_authz::org_rows::stored_account_membership(&caller, standing.org_id)
    {
        memberships.push(membership);
    }

    let mut org_ids: Vec<Uuid> = memberships.iter().map(|m| m.org_id).collect();

    // Orgs the caller is ACTING AS. While an assume-role session is live, staff
    // effectively *are* an Owner of that org (`org_context` synthesizes exactly
    // that), so the org must appear in their org list — otherwise the frontend
    // can't resolve `/{slug}` and the operator is told "You don't have permission"
    // for a tenant they are, at that moment, administering.
    //
    // The old escape hatch was the admin org directory, but the admin surface is
    // closed while acting (`assume::block_admin_while_acting`), which is what
    // broke this. Making the list honest is better than punching a hole in the
    // block: the truth is that you have this org right now.
    let assumed: Vec<Uuid> = oxy_server_authz::assume::live_sessions_for(&db, &caller)
        .await
        .into_iter()
        .map(|s| s.org_id)
        .collect();
    for id in &assumed {
        if !org_ids.contains(id) {
            org_ids.push(*id);
        }
    }

    // Discovery follows the grant (API-tokens design §4.5): an API token lists
    // only the orgs it covers, so `oxyc` sees exactly what the token can reach
    // and nothing it would then be refused. A session lists everything.
    org_ids.retain(|org_id| caller.touches_org(*org_id));

    if org_ids.is_empty() {
        return Ok(Json(vec![]));
    }

    let orgs = Organizations::find()
        .filter(organizations::Column::Id.is_in(org_ids.clone()))
        .all(&db)
        .await
        .map_err(|e| {
            tracing::error!("Failed to query organizations: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;

    let member_counts = count_members_per_org(&db, &org_ids).await?;
    let workspace_counts = count_workspaces_per_org(&db, &org_ids).await?;

    // The role an assumed org resolves to is NOT always Owner. Staff act as Owner;
    // a partner acting as a client is synthesized as Admin (see
    // `assume::ActingAs::org_role`). Label each assumed org with the role the
    // server will actually enforce for it — hardcoding "owner" would surface
    // owner-only affordances (delete-org, billing, promote) that then 403, which is
    // exactly the mismatch this block is supposed to avoid.
    let mut assumed_role: std::collections::HashMap<Uuid, org_members::OrgRole> =
        Default::default();
    // …and under an API token, never more than its ceiling over the org. A token
    // granted only workspaces there reaches no org route, so it reads as a member.
    let capped = |org_id: Uuid, role: org_members::OrgRole| {
        let ceiling = caller
            .org_ceiling(org_id)
            .unwrap_or(oxy_authz::RoleCeiling::Viewer);
        oxy_server_authz::org_rows::cap_stored_org_role(role, ceiling)
    };
    for org_id in &assumed {
        if let Some(authority) = oxy_server_authz::assume::may_act_as(&db, &caller, *org_id).await {
            assumed_role.insert(
                *org_id,
                oxy_server_authz::org_rows::stored_acting_role(authority),
            );
        }
    }

    // Resolved to the role the server enforces (an assumed org is not always
    // Owner, a token is capped), then asked of the `WorkspaceProvision` ring.
    let roles: Vec<(Uuid, org_members::OrgRole)> = orgs
        .iter()
        .filter_map(|org| {
            let role = match memberships.iter().find(|m| m.org_id == org.id) {
                Some(m) => m.role.clone(),
                None => assumed_role.get(&org.id)?.clone(),
            };
            Some((org.id, capped(org.id, role)))
        })
        .collect();
    let may_provision = oxy_server_authz::workspace_provision_orgs(&db, &caller, &roles).await;

    let responses: Vec<OrgResponse> = orgs
        .iter()
        .filter_map(|org| {
            // A real membership wins; otherwise this org is here because we're
            // acting as it, and the label is the role `org_context` will actually
            // synthesize — never more, never less.
            let role = match memberships.iter().find(|m| m.org_id == org.id) {
                Some(m) => m.role.clone(),
                None => assumed_role.get(&org.id)?.clone(),
            };
            let role = capped(org.id, role).as_str().to_string();
            Some(OrgResponse {
                id: org.id,
                name: org.name.clone(),
                slug: org.slug.clone(),
                role,
                created_at: org.created_at.to_rfc3339(),
                updated_at: org.updated_at.to_rfc3339(),
                has_logo: org.logo.is_some(),
                workspace_count: Some(workspace_counts.get(&org.id).copied().unwrap_or(0)),
                member_count: Some(member_counts.get(&org.id).copied().unwrap_or(0)),
                may_provision_workspace: Some(may_provision.contains(&org.id)),
            })
        })
        .collect();

    Ok(Json(responses))
}

/// The `may_provision_workspace` answer for the one org a request is scoped to.
async fn may_provision_workspace(
    db: &sea_orm::DatabaseConnection,
    user: &oxy_auth::types::AuthenticatedUser,
    ctx: &contracts_authz::org_context::OrgContext,
) -> bool {
    let caller = oxy_server_authz::Caller::from_user(user);
    oxy_server_authz::workspace_provision_orgs(
        db,
        &caller,
        &[(
            ctx.org.id,
            oxy_server_authz::org_rows::stored_org_role(ctx.membership.role.clone()),
        )],
    )
    .await
    .contains(&ctx.org.id)
}

/// GET /orgs/:org_id
pub async fn get_org(
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    OrgContextExtractor(ctx): OrgContextExtractor,
) -> Result<Json<OrgResponse>, StatusCode> {
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("DB connection error: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let mut resp = org_response(
        &oxy_server_authz::org_rows::stored_org_row(&ctx.org),
        &oxy_server_authz::org_rows::stored_org_role(ctx.membership.role.clone()),
    );
    resp.may_provision_workspace = Some(may_provision_workspace(&db, &user, &ctx).await);
    Ok(Json(resp))
}

/// PATCH /orgs/:org_id
pub async fn update_org(
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    OrgAdmin(ctx): OrgAdmin,
    Json(req): Json<UpdateOrgRequest>,
) -> Result<Json<OrgResponse>, StatusCode> {
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("DB connection error: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;

    let mut active: organizations::ActiveModel =
        oxy_server_authz::org_rows::stored_org_row(&ctx.org).into();
    if let Some(name) = req.name {
        active.name = ActiveValue::Set(name);
    }
    if let Some(slug) = req.slug {
        let normalized = slugify_name(&slug);
        if normalized.is_empty() {
            return Err(StatusCode::BAD_REQUEST);
        }
        if is_reserved_slug(&normalized) {
            // 422 distinguishes "forbidden name" (it would shadow a top-level
            // frontend route) from a real slug-already-taken collision.
            return Err(StatusCode::UNPROCESSABLE_ENTITY);
        }
        active.slug = ActiveValue::Set(normalized);
    }
    active.updated_at = ActiveValue::Set(Utc::now().fixed_offset());

    let updated = active.update(&db).await.map_err(|e| {
        let msg = e.to_string();
        if msg.contains("unique") || msg.contains("duplicate") {
            tracing::warn!("Slug uniqueness conflict on update (caught at DB level): {e}");
            return StatusCode::CONFLICT;
        }
        tracing::error!("Failed to update organization: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;

    // An org slug is half the custom-app resolution cache key, and the cached
    // org row also feeds `AppRuntimeConfig`. Without this the old slug keeps
    // resolving for up to the TTL and the serve-time base-path rewrite is
    // computed against a prefix that no longer exists. This is the tenant-facing
    // rename — an org admin renaming their own org — and is far more common than
    // the staff path in `admin::orgs_admin::rename_org`. Keyed on the OLD slug:
    // that is the entry that exists, and the new one was never cached.
    oxy_custom_apps::cache::invalidate_app_resolution_cache_for_org(&ctx.org.slug);

    let mut resp = org_response(
        &updated,
        &oxy_server_authz::org_rows::stored_org_role(ctx.membership.role.clone()),
    );
    resp.may_provision_workspace = Some(may_provision_workspace(&db, &user, &ctx).await);
    Ok(Json(resp))
}

/// Tear down the org's OLTP database — staging branch first — ahead of the
/// org row. The tenant-facing org delete's step; the staff console's runs
/// [`delete_org_oltp_branches`] instead.
///
/// OLTP is org-keyed, not workspace-keyed, so it is one call rather than a
/// loop — and it has to happen BEFORE the delete, because the row carrying the
/// provider's project id goes with the org (FK ON DELETE CASCADE).
///
/// On Neon that project is a real, billing resource: losing the row without
/// deleting the project leaves something nobody can find and nobody stops
/// paying for. The staging branch is a copy of the org's data, and the MSA's
/// 30-day deletion commitment rests on it going with the org (env design §11
/// #16, ruled 2026-09-29) — `deprovision` deletes it before the project.
/// Failure is logged rather than fatal, matching airhouse — a provider outage
/// must not make an org undeletable — but it is logged at `error`, because
/// that line is the only way back to an orphan.
pub async fn deprovision_org_oltp(db: &sea_orm::DatabaseConnection, org_id: Uuid) {
    match oxy_oltp::provisioner::from_env(db.clone()).await {
        Ok(provisioner) => {
            if let Err(e) = provisioner.deprovision(org_id).await {
                tracing::error!(
                    org_id = %org_id,
                    "OLTP deprovisioning failed; the provider-side database or its staging \
                     branch may be orphaned and still billing: {e}"
                );
            }
        }
        // Disabled or misconfigured OLTP is the common case, and an org with no
        // OLTP database has nothing to deprovision.
        Err(e) => tracing::debug!(org_id = %org_id, "OLTP not configured: {e}"),
    }
}

/// Delete the org's OLTP **staging branch** — and nothing of production.
///
/// What the staff console's org delete runs. A branch is a copy of the org's
/// data, so it goes with the org (env design §11 #16). Production's database is
/// not this path's to destroy: the org row delete that follows can still fail
/// (an FK answers 409 and the org lives on), and a teardown of production here
/// would leave a live org with no database, under a capability that is not
/// the OLTP one and with no audit row. Logged, not fatal, like the rest.
pub async fn delete_org_oltp_branches(db: &sea_orm::DatabaseConnection, org_id: Uuid) {
    match oxy_oltp::provisioner::from_env(db.clone()).await {
        Ok(provisioner) => {
            if let Err(e) = provisioner.delete_branches(org_id).await {
                tracing::error!(
                    org_id = %org_id,
                    "OLTP staging-branch deletion failed; the copy may be orphaned: {e}"
                );
            }
        }
        Err(e) => tracing::debug!(org_id = %org_id, "OLTP not configured: {e}"),
    }
}

/// DELETE /orgs/:org_id
pub async fn delete_org(OrgOwner(ctx): OrgOwner) -> Result<StatusCode, StatusCode> {
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("DB connection error: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;

    // The org delete below cascades its workspaces away (FK ON DELETE CASCADE),
    // so capture their ids up front — we need them both to delete their airhouse
    // tenants and to clean up their orphaned schedule rows (after the delete),
    // neither of which the cascade handles.
    let workspace_ids: Vec<Uuid> = match workspaces::Entity::find()
        .filter(workspaces::Column::OrgId.eq(ctx.org.id))
        .select_only()
        .column(workspaces::Column::Id)
        .into_tuple()
        .all(&db)
        .await
    {
        Ok(ids) => ids,
        Err(e) => {
            tracing::warn!(
                org_id = %ctx.org.id,
                "failed to list org workspaces for cleanup: {e}"
            );
            Vec::new()
        }
    };

    // Read, not removed: the cascade takes the rows that name each workspace's
    // airhouse tenant, so they are recorded for removal in the org delete's
    // own transaction and a worker removes them once it commits.
    let tenants = airhouse::workspace_delete::tenants_of(&db, &workspace_ids).await;

    deprovision_org_oltp(&db, ctx.org.id).await;

    let delete_failed = |e: sea_orm::DbErr| {
        tracing::error!("Failed to delete organization: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    };
    let txn = db.begin().await.map_err(delete_failed)?;
    Organizations::delete_by_id(ctx.org.id)
        .exec(&txn)
        .await
        .map_err(delete_failed)?;
    airhouse::workspace_delete::record(&txn, &tenants)
        .await
        .map_err(delete_failed)?;
    txn.commit().await.map_err(delete_failed)?;

    // Schedules carry a plain `workspace_id` with no FK, so the org-delete
    // cascade above leaves them behind — remove each cascaded workspace's rows
    // or their health_eval/monitor schedules keep firing into the dead-letter
    // queue.
    for workspace_id in &workspace_ids {
        agentic_runtime::schedules::cleanup_workspace_schedules(&db, *workspace_id).await;
    }

    // The org delete cascades its apps away, but a cached `(org_slug, app_slug)`
    // resolution outlives them — and the access check that follows is computed
    // from the cached app model, so without this a global app admin can still be
    // served bundle bytes from a deleted org until the TTL expires.
    oxy_custom_apps::cache::invalidate_app_resolution_cache_for_org(&ctx.org.slug);

    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
#[path = "organizations_tests.rs"]
mod organizations_tests;
