//! V3-e1 parity: the contract's role converts from and orders as every stored
//! value does, and the override's `max` and the ceiling's cap give what they
//! gave on the stored type. Every stored value is enumerated (`Iterable`), so a
//! variant added to the stored enum is checked here without editing a list.

use super::member_role;
use contracts_authz::WorkspaceRole;
use entity::org_members::OrgRole;
use entity::workspace_members::WorkspaceRole as Stored;
use oxy_authz::RoleCeiling;
use sea_orm::{ActiveEnum, Iterable};

const CEILINGS: [RoleCeiling; 4] = [
    RoleCeiling::Viewer,
    RoleCeiling::Member,
    RoleCeiling::Admin,
    RoleCeiling::Owner,
];

/// `cap_workspace_role` as it read before V3-e1, on the stored type.
fn old_cap(role: Stored, ceiling: RoleCeiling) -> Stored {
    let cap = match ceiling {
        RoleCeiling::Viewer => Stored::Viewer,
        RoleCeiling::Member => Stored::Member,
        RoleCeiling::Admin => Stored::Admin,
        RoleCeiling::Owner => Stored::Owner,
    };
    std::cmp::min(role, cap)
}

/// The org-derived role, before (stored) and after (contract).
fn derived(org: &OrgRole) -> (Stored, WorkspaceRole) {
    match org {
        OrgRole::Owner => (Stored::Owner, WorkspaceRole::Owner),
        OrgRole::Admin => (Stored::Admin, WorkspaceRole::Admin),
        OrgRole::Member => (Stored::Member, WorkspaceRole::Member),
    }
}

#[test]
fn every_stored_role_converts_and_orders_identically() {
    let all: Vec<Stored> = Stored::iter().collect();
    assert_eq!(all.len(), 4);
    for a in &all {
        let ca = member_role(a.clone());
        assert_eq!(ca.as_str(), a.as_str());
        assert_eq!(ca.as_str(), a.to_value());
        assert_eq!(ca.level(), a.level());
        // The serde form agrees, independently of the hand-written match.
        let via_serde: WorkspaceRole =
            serde_json::from_str(&serde_json::to_string(a).unwrap()).unwrap();
        assert_eq!(via_serde, ca);
        for b in &all {
            let cb = member_role(b.clone());
            assert_eq!(ca.cmp(&cb), a.cmp(b), "{a:?} vs {b:?}");
            assert_eq!(ca.partial_cmp(&cb), a.partial_cmp(b));
            assert_eq!(ca == cb, a == b);
            assert_eq!(
                std::cmp::max(ca.clone(), cb.clone()).as_str(),
                std::cmp::max(a.clone(), b.clone()).as_str()
            );
            assert_eq!(
                std::cmp::min(ca.clone(), cb.clone()).as_str(),
                std::cmp::min(a.clone(), b.clone()).as_str()
            );
        }
    }
}

#[test]
fn cap_workspace_role_is_unchanged_for_every_role_and_ceiling() {
    for role in Stored::iter() {
        for ceiling in CEILINGS {
            assert_eq!(
                contracts_authz::cap_workspace_role(member_role(role.clone()), ceiling).as_str(),
                old_cap(role.clone(), ceiling).as_str(),
                "{role:?} under {ceiling:?}"
            );
        }
    }
}

/// The hunk itself: `max(org_derived, member_role(row))` then the cap,
/// for every org role, every stored row and every ceiling.
#[test]
fn the_override_then_the_cap_is_unchanged_for_every_input() {
    let mut cases = 0;
    for org in OrgRole::iter() {
        let (old_derived, new_derived) = derived(&org);
        for row in Stored::iter() {
            let old = std::cmp::max(old_derived.clone(), row.clone());
            let new = std::cmp::max(new_derived.clone(), member_role(row.clone()));
            assert_eq!(new.as_str(), old.as_str(), "{org:?} + {row:?}");
            for ceiling in CEILINGS {
                assert_eq!(
                    contracts_authz::cap_workspace_role(new.clone(), ceiling).as_str(),
                    old_cap(old.clone(), ceiling).as_str()
                );
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 3 * 4 * 4);
}

#[test]
fn every_stored_user_status_converts_identically() {
    let all: Vec<entity::users::UserStatus> = entity::users::UserStatus::iter().collect();
    assert_eq!(all.len(), 2);
    for status in all {
        // The conversion `gate_authn` writes, restated: the contract's
        // variant of the same name.
        let converted = match status {
            entity::users::UserStatus::Active => contracts_authz::UserStatus::Active,
            entity::users::UserStatus::Deleted => contracts_authz::UserStatus::Deleted,
        };
        let via_serde: contracts_authz::UserStatus =
            serde_json::from_str(&serde_json::to_string(&status).unwrap()).unwrap();
        assert_eq!(via_serde, converted);
        assert_eq!(converted.as_str(), status.as_str());
        assert_eq!(converted.as_str(), status.to_value());
    }
}
