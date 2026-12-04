//! The role and status vocabulary the port speaks in, declared here rather than
//! taken from `entity`: a workspace member's role and a user's status (domain
//! V3-e1), and an org member's role (V3-e2).
//!
//! The values and their order are the ones the `workspace_members.role`,
//! `users.status` and `org_members.role` columns hold; `entity`'s sea-orm
//! enums stay the storage types. A crate that reads one and hands the other
//! converts with an **exhaustive `match`**, never a `From` impl: the orphan rule
//! allows one only in `entity` or here, and neither may name the other without
//! a new kernel edge. A variant added to either side then fails to compile at
//! every conversion until it is mapped.

use std::str::FromStr;

/// An org member's role, most authority first.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum OrgRole {
    Owner,
    Admin,
    Member,
}

impl OrgRole {
    /// The stored value (`org_members.role`).
    pub fn as_str(&self) -> &'static str {
        match self {
            OrgRole::Owner => "owner",
            OrgRole::Admin => "admin",
            OrgRole::Member => "member",
        }
    }

    /// The rank the order is by: Owner > Admin > Member.
    pub fn level(&self) -> u8 {
        match self {
            OrgRole::Owner => 2,
            OrgRole::Admin => 1,
            OrgRole::Member => 0,
        }
    }
}

impl PartialOrd for OrgRole {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for OrgRole {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.level().cmp(&other.level())
    }
}

impl FromStr for OrgRole {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "owner" => Ok(Self::Owner),
            "admin" => Ok(Self::Admin),
            "member" => Ok(Self::Member),
            _ => Err(format!("Invalid org role: {s}")),
        }
    }
}

/// A workspace member's role, most authority first.
/// Serialized as the stored enum serializes (`"Owner"`, …): a queued task's
/// payload that carries a role reads the same before and after V3-e1.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum WorkspaceRole {
    Owner,
    Admin,
    Member,
    Viewer,
}

impl WorkspaceRole {
    /// The stored value (`workspace_members.role`).
    pub fn as_str(&self) -> &'static str {
        match self {
            WorkspaceRole::Owner => "owner",
            WorkspaceRole::Admin => "admin",
            WorkspaceRole::Member => "member",
            WorkspaceRole::Viewer => "viewer",
        }
    }

    /// The rank the order is by: Owner > Admin > Member > Viewer.
    pub fn level(&self) -> u8 {
        match self {
            WorkspaceRole::Owner => 3,
            WorkspaceRole::Admin => 2,
            WorkspaceRole::Member => 1,
            WorkspaceRole::Viewer => 0,
        }
    }
}

impl PartialOrd for WorkspaceRole {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for WorkspaceRole {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.level().cmp(&other.level())
    }
}

impl FromStr for WorkspaceRole {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "owner" => Ok(Self::Owner),
            "admin" => Ok(Self::Admin),
            "member" => Ok(Self::Member),
            "viewer" => Ok(Self::Viewer),
            _ => Err(format!("Invalid workspace role: {s}")),
        }
    }
}

/// A user's account status.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum UserStatus {
    Active,
    Deleted,
}

impl UserStatus {
    /// The stored value (`users.status`).
    pub fn as_str(&self) -> &'static str {
        match self {
            UserStatus::Active => "active",
            UserStatus::Deleted => "deleted",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The order is the rank, as the stored enum orders it.
    #[test]
    fn roles_order_by_authority() {
        assert!(OrgRole::Owner > OrgRole::Admin && OrgRole::Admin > OrgRole::Member);
        assert!(WorkspaceRole::Owner > WorkspaceRole::Admin);
        assert!(WorkspaceRole::Admin > WorkspaceRole::Member);
        assert!(WorkspaceRole::Member > WorkspaceRole::Viewer);
    }

    /// The wire form matches the stored enum's serde form, so a payload written
    /// before V3-e1 (an eval run's `role`) still reads.
    #[test]
    fn roles_serialize_as_the_stored_enum_does() {
        for (role, stored) in [
            (
                WorkspaceRole::Owner,
                entity::workspace_members::WorkspaceRole::Owner,
            ),
            (
                WorkspaceRole::Admin,
                entity::workspace_members::WorkspaceRole::Admin,
            ),
            (
                WorkspaceRole::Member,
                entity::workspace_members::WorkspaceRole::Member,
            ),
            (
                WorkspaceRole::Viewer,
                entity::workspace_members::WorkspaceRole::Viewer,
            ),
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

    /// Every stored value parses back to the role that writes it.
    #[test]
    fn roles_round_trip_through_their_stored_values() {
        for role in [OrgRole::Owner, OrgRole::Admin, OrgRole::Member] {
            assert_eq!(role.as_str().parse::<OrgRole>(), Ok(role));
        }
        for role in [
            WorkspaceRole::Owner,
            WorkspaceRole::Admin,
            WorkspaceRole::Member,
            WorkspaceRole::Viewer,
        ] {
            assert_eq!(role.as_str().parse::<WorkspaceRole>(), Ok(role));
        }
    }
}
