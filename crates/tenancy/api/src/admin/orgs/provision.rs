//! Provisioning an org with its first owner: the policy and the writes, free of HTTP.
//!
//! `POST /admin/orgs` parses and authorizes, then calls [`provision_org`]; the handler
//! owns the transport (status codes, the invitation email, the response body).

use chrono::Utc;
use entity::filters::UserQueryFilterExt;
use entity::org_invitations::InviteStatus;
use entity::org_members::OrgRole;
use entity::{org_invitations, org_members, organizations, users};
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, DatabaseConnection, DatabaseTransaction, DbErr,
    EntityTrait, QueryFilter, Set, TransactionTrait,
};
use uuid::Uuid;

use crate::organizations::{is_reserved_slug, normalize_invite_email, slugify_name};

/// Why provisioning stopped. The handler maps each to its status, so the order of the
/// checks in [`provision_org`] is the order a caller meets them.
#[derive(Debug)]
pub(super) enum ProvisionError {
    /// A well-formed request with an unusable field: blank name, empty or reserved
    /// slug, malformed owner email.
    Unprocessable,
    /// The slug is taken, caught by the pre-check or by the DB's UNIQUE constraint.
    Conflict,
    /// Anything else the database refused.
    Db(DbErr),
}

/// What the caller asked for, as sent.
pub(super) struct NewOrg {
    pub(super) name: String,
    pub(super) slug: Option<String>,
    pub(super) owner_email: String,
}

/// An Owner-role invitation staged by [`provision_org`]; the caller emails it once the
/// org is committed.
#[derive(Debug, Clone)]
pub(super) struct PendingInvite {
    pub(super) to_email: String,
    pub(super) token: String,
}

/// A committed org and what happened to its owner.
pub(super) struct ProvisionedOrg {
    pub(super) org: organizations::Model,
    /// The normalized owner email.
    pub(super) owner_email: String,
    /// The email belonged to a user, added as Owner immediately (else invited).
    pub(super) seeded: bool,
    /// Set iff the owner was invited rather than seeded.
    pub(super) pending_invite: Option<PendingInvite>,
}

impl ProvisionedOrg {
    /// `"seeded"` or `"invited"`, as the response and the audit log name it.
    pub(super) fn owner_status(&self) -> &'static str {
        if self.seeded { "seeded" } else { "invited" }
    }
}

/// The two ways to onboard an owner. Kept as a pure decision so the seed-vs-invite
/// policy is unit-testable without Postgres (mirrors `plan_owner_transfer`).
#[derive(Debug, PartialEq, Eq)]
pub(super) enum OwnerSeed {
    /// The email already belongs to a user — add them as Owner directly.
    SeedMember { user_id: Uuid },
    /// No account yet — create an Owner-role invitation and email it.
    InviteOwner { email: String },
}

pub(super) fn plan_owner_seeding(existing_user_id: Option<Uuid>, email: &str) -> OwnerSeed {
    match existing_user_id {
        Some(user_id) => OwnerSeed::SeedMember { user_id },
        None => OwnerSeed::InviteOwner {
            email: email.to_string(),
        },
    }
}

/// The request after its fields were checked.
struct ValidOrg {
    name: String,
    slug: String,
    owner_email: String,
}

/// Create an organization and onboard its owner in one step.
///
/// If the owner email is a known live user they are seeded as `Owner`; otherwise an
/// `Owner`-role invitation is created (7-day expiry) and handed back for the caller to
/// email. The org is created with no workspace: it gets one when its repository is
/// connected. Postgres only, so any replica serves it.
pub(super) async fn provision_org(
    db: &DatabaseConnection,
    request: NewOrg,
    inviter: Uuid,
) -> Result<ProvisionedOrg, ProvisionError> {
    let valid = validate(&request)?;
    // Best-effort slug uniqueness pre-check; the DB UNIQUE constraint is the
    // real guard against races (handled on insert below).
    ensure_slug_free(db, &valid.slug).await?;
    let plan = plan_for_owner(db, &valid.owner_email).await?;
    let (org, pending_invite) = insert_org_with_owner(db, &valid, &plan, inviter).await?;
    Ok(ProvisionedOrg {
        org,
        owner_email: valid.owner_email,
        seeded: matches!(plan, OwnerSeed::SeedMember { .. }),
        pending_invite,
    })
}

/// Name, slug and owner email, in the order a caller is told about them.
fn validate(request: &NewOrg) -> Result<ValidOrg, ProvisionError> {
    let name = request.name.trim().to_string();
    if name.is_empty() {
        return Err(ProvisionError::Unprocessable);
    }
    // Explicit slug wins; otherwise derive from the name.
    let slug_source = request
        .slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(name.as_str());
    let slug = slugify_name(slug_source);
    if slug.is_empty() || is_reserved_slug(&slug) {
        // Empty → unusable; reserved → would shadow a top-level route. Both are
        // 422 (unprocessable), distinct from a real slug-taken 409.
        return Err(ProvisionError::Unprocessable);
    }
    // Normalize + format-check the owner email (shared with the invite path). A
    // malformed email is a 422 (well-formed request, unprocessable field) — the
    // same shape as the reserved-slug case above, and what the client maps.
    let owner_email =
        normalize_invite_email(&request.owner_email).map_err(|_| ProvisionError::Unprocessable)?;
    Ok(ValidOrg {
        name,
        slug,
        owner_email,
    })
}

async fn ensure_slug_free(db: &DatabaseConnection, slug: &str) -> Result<(), ProvisionError> {
    let taken = organizations::Entity::find()
        .filter(organizations::Column::Slug.eq(slug))
        .one(db)
        .await
        .map_err(ProvisionError::Db)?
        .is_some();
    if taken {
        return Err(ProvisionError::Conflict);
    }
    Ok(())
}

/// Resolve the owner email to an existing LIVE user (read-only, pre-txn). Only
/// an active account is seeded as Owner; a deleted/suspended match falls
/// through to the invite path rather than handing the org to an inactive account.
async fn plan_for_owner(
    db: &DatabaseConnection,
    owner_email: &str,
) -> Result<OwnerSeed, ProvisionError> {
    let existing_user = users::Entity::find()
        .filter_active_by_email(owner_email)
        .one(db)
        .await
        .map_err(ProvisionError::Db)?;
    Ok(plan_owner_seeding(existing_user.map(|u| u.id), owner_email))
}

/// One transaction: the org, then its owner (a member row or a staged invitation).
/// No workspace: one exists only once a repository backs it, so the org shows its
/// setup screen until the repository is connected.
async fn insert_org_with_owner(
    db: &DatabaseConnection,
    valid: &ValidOrg,
    plan: &OwnerSeed,
    inviter: Uuid,
) -> Result<(organizations::Model, Option<PendingInvite>), ProvisionError> {
    let now = Utc::now().fixed_offset();
    let tx = db.begin().await.map_err(ProvisionError::Db)?;
    let org = organizations::ActiveModel {
        id: Set(Uuid::new_v4()),
        name: Set(valid.name.clone()),
        slug: Set(valid.slug.clone()),
        logo: ActiveValue::NotSet,
        logo_content_type: ActiveValue::NotSet,
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(&tx)
    .await
    .map_err(map_insert_conflict)?;

    let pending_invite = match plan {
        OwnerSeed::SeedMember { user_id } => {
            seed_owner(&tx, org.id, *user_id).await?;
            None
        }
        OwnerSeed::InviteOwner { email } => {
            Some(stage_owner_invite(&tx, org.id, email, inviter).await?)
        }
    };
    tx.commit().await.map_err(ProvisionError::Db)?;
    Ok((org, pending_invite))
}

async fn seed_owner(
    tx: &DatabaseTransaction,
    org_id: Uuid,
    user_id: Uuid,
) -> Result<(), ProvisionError> {
    let now = Utc::now().fixed_offset();
    org_members::ActiveModel {
        id: Set(Uuid::new_v4()),
        org_id: Set(org_id),
        user_id: Set(user_id),
        role: Set(OrgRole::Owner),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(tx)
    .await
    .map_err(ProvisionError::Db)?;
    Ok(())
}

async fn stage_owner_invite(
    tx: &DatabaseTransaction,
    org_id: Uuid,
    email: &str,
    inviter: Uuid,
) -> Result<PendingInvite, ProvisionError> {
    let now = Utc::now().fixed_offset();
    let token = Uuid::new_v4().to_string();
    org_invitations::ActiveModel {
        id: Set(Uuid::new_v4()),
        org_id: Set(org_id),
        email: Set(email.to_string()),
        role: Set(OrgRole::Owner),
        invited_by: Set(inviter),
        token: Set(token.clone()),
        status: Set(InviteStatus::Pending),
        expires_at: Set((Utc::now() + chrono::Duration::days(7)).fixed_offset()),
        created_at: Set(now),
    }
    .insert(tx)
    .await
    .map_err(ProvisionError::Db)?;
    Ok(PendingInvite {
        to_email: email.to_string(),
        token,
    })
}

/// Map an org-insert DbErr: slug collisions caught at the DB UNIQUE constraint become
/// a conflict; everything else stays a database error.
fn map_insert_conflict(e: DbErr) -> ProvisionError {
    let msg = e.to_string();
    if msg.contains("unique") || msg.contains("duplicate") {
        tracing::warn!("admin create_org slug conflict (DB-level): {e}");
        return ProvisionError::Conflict;
    }
    ProvisionError::Db(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeding_adds_existing_user_as_owner() {
        let uid = Uuid::new_v4();
        assert_eq!(
            plan_owner_seeding(Some(uid), "owner@example.com"),
            OwnerSeed::SeedMember { user_id: uid },
            "a known user is seeded directly as Owner"
        );
    }

    #[test]
    fn seeding_invites_unknown_email_as_owner() {
        assert_eq!(
            plan_owner_seeding(None, "new@example.com"),
            OwnerSeed::InviteOwner {
                email: "new@example.com".to_string()
            },
            "an unknown email gets an Owner-role invitation"
        );
    }

    #[test]
    fn a_blank_name_is_unprocessable() {
        let request = NewOrg {
            name: "   ".to_string(),
            slug: None,
            owner_email: "owner@example.com".to_string(),
        };
        assert!(matches!(
            validate(&request),
            Err(ProvisionError::Unprocessable)
        ));
    }

    #[test]
    fn the_slug_derives_from_the_name_and_the_email_is_normalized() {
        let request = NewOrg {
            name: " Acme Co ".to_string(),
            slug: None,
            owner_email: " Owner@Example.com ".to_string(),
        };
        let valid = validate(&request).expect("valid");
        assert_eq!(valid.name, "Acme Co");
        assert_eq!(valid.slug, slugify_name("Acme Co"));
        assert_eq!(valid.owner_email, "owner@example.com");
    }
}
