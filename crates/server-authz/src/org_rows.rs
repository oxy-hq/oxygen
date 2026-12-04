//! The stored org rows as the authz contract's shapes (domain V3-e2): the
//! one place the fact loader turns an `organizations` / `org_members` row and
//! its role into `oxy_authz::{OrgRow, OrgMembership, OrgRole}`.
//!
//! Exhaustive conversions, never `From` impls: the orphan rule allows one only
//! in `entity` or `oxy-authz`, and neither may name the other without a
//! new kernel edge. A role variant added to either side fails to compile here
//! until it is mapped; a column added to a row is not copied until it is
//! listed here.

use oxy_authz::{OrgMembership, OrgRole, OrgRow};

/// A stored `org_members.role` as the contract's role.
pub fn org_role(role: entity::org_members::OrgRole) -> OrgRole {
    use entity::org_members::OrgRole as Stored;
    match role {
        Stored::Owner => OrgRole::Owner,
        Stored::Admin => OrgRole::Admin,
        Stored::Member => OrgRole::Member,
    }
}

/// The contract's role as the stored `org_members.role`.
pub fn stored_org_role(role: OrgRole) -> entity::org_members::OrgRole {
    use entity::org_members::OrgRole as Stored;
    match role {
        OrgRole::Owner => Stored::Owner,
        OrgRole::Admin => Stored::Admin,
        OrgRole::Member => Stored::Member,
    }
}

/// An `organizations` row as the org a request targets.
pub fn org_row(org: entity::organizations::Model) -> OrgRow {
    OrgRow {
        id: org.id,
        name: org.name,
        slug: org.slug,
        logo: org.logo,
        logo_content_type: org.logo_content_type,
        created_at: org.created_at,
        updated_at: org.updated_at,
    }
}

/// An `org_members` row as the caller's membership.
pub fn membership(row: entity::org_members::Model) -> OrgMembership {
    OrgMembership {
        id: row.id,
        org_id: row.org_id,
        user_id: row.user_id,
        role: org_role(row.role),
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

/// The org a request targets as the stored `organizations` row, for a
/// surface that writes it back (`ActiveModel::from`) or hands it to code that
/// reads the stored shape. Every column copied.
pub fn stored_org_row(org: &OrgRow) -> entity::organizations::Model {
    entity::organizations::Model {
        id: org.id,
        name: org.name.clone(),
        slug: org.slug.clone(),
        logo: org.logo.clone(),
        logo_content_type: org.logo_content_type.clone(),
        created_at: org.created_at,
        updated_at: org.updated_at,
    }
}

/// The caller's membership as the stored `org_members` row shape.
pub fn stored_membership(m: OrgMembership) -> entity::org_members::Model {
    entity::org_members::Model {
        id: m.id,
        org_id: m.org_id,
        user_id: m.user_id,
        role: stored_org_role(m.role),
        created_at: m.created_at,
        updated_at: m.updated_at,
    }
}

/// The role an assume-role authority acts with, as the stored role, for a
/// surface that lists orgs by their stored rows.
pub fn stored_acting_role(authority: oxy_authz::ActingAs) -> entity::org_members::OrgRole {
    stored_org_role(authority.org_role())
}

/// [`oxy_authz::cap_org_role`] over a stored role.
pub fn cap_stored_org_role(
    role: entity::org_members::OrgRole,
    ceiling: oxy_authz::RoleCeiling,
) -> entity::org_members::OrgRole {
    stored_org_role(oxy_authz::cap_org_role(org_role(role), ceiling))
}

/// A service account's synthesized membership of `org_id`
/// ([`oxy_authz::Caller::account_membership`]) as the stored row shape.
pub fn stored_account_membership(
    caller: &oxy_authz::Caller,
    org_id: uuid::Uuid,
) -> Option<entity::org_members::Model> {
    caller.account_membership(org_id).map(stored_membership)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row survives the round trip through the contract's shape unchanged.
    #[test]
    fn rows_round_trip() {
        let now = chrono::Utc::now().fixed_offset();
        let org = entity::organizations::Model {
            id: uuid::Uuid::from_u128(1),
            name: "Acme".into(),
            slug: "acme".into(),
            logo: Some(vec![1, 2]),
            logo_content_type: Some("image/png".into()),
            created_at: now,
            updated_at: now,
        };
        assert_eq!(stored_org_row(&org_row(org.clone())), org);
        let member = entity::org_members::Model {
            id: uuid::Uuid::from_u128(2),
            org_id: org.id,
            user_id: uuid::Uuid::from_u128(3),
            role: entity::org_members::OrgRole::Admin,
            created_at: now,
            updated_at: now,
        };
        assert_eq!(stored_membership(membership(member.clone())), member);
    }

    /// Both directions are inverse over every role.
    #[test]
    fn org_roles_round_trip() {
        for role in [OrgRole::Owner, OrgRole::Admin, OrgRole::Member] {
            assert_eq!(org_role(stored_org_role(role.clone())), role);
        }
    }

    /// The authz roles' wire form matches the stored enums' serde form, so a
    /// payload written before V3-e1 (an eval run's `role`) still reads. It
    /// lived in `contracts-authz`'s `roles.rs` until V3-f folded that crate into
    /// `oxy-authz`, which may not name `entity` even for a test.
    #[test]
    fn roles_serialize_as_the_stored_enum_does() {
        use entity::workspace_members::WorkspaceRole as StoredWorkspaceRole;
        use oxy_authz::{UserStatus, WorkspaceRole};
        for (role, stored) in [
            (WorkspaceRole::Owner, StoredWorkspaceRole::Owner),
            (WorkspaceRole::Admin, StoredWorkspaceRole::Admin),
            (WorkspaceRole::Member, StoredWorkspaceRole::Member),
            (WorkspaceRole::Viewer, StoredWorkspaceRole::Viewer),
        ] {
            assert_eq!(
                serde_json::to_string(&role).unwrap(),
                serde_json::to_string(&stored).unwrap()
            );
        }
        for (role, stored) in [
            (OrgRole::Owner, entity::org_members::OrgRole::Owner),
            (OrgRole::Admin, entity::org_members::OrgRole::Admin),
            (OrgRole::Member, entity::org_members::OrgRole::Member),
        ] {
            assert_eq!(
                serde_json::to_string(&role).unwrap(),
                serde_json::to_string(&stored).unwrap()
            );
        }
        for (status, stored) in [
            (UserStatus::Active, entity::users::UserStatus::Active),
            (UserStatus::Deleted, entity::users::UserStatus::Deleted),
        ] {
            assert_eq!(
                serde_json::to_string(&status).unwrap(),
                serde_json::to_string(&stored).unwrap()
            );
        }
    }
}
