//! Copying a secret between workspaces, against the door an assume-role session
//! opens through, over the parent module's caller shapes.

use oxy_authz::{
    Action, Cap, PlatformRole, PlatformStanding, PrincipalFacts, Resource, Scope, allows,
};
use uuid::Uuid;

use super::{org, scenarios, user, ws_id};

// ── Copying a secret between workspaces ────────────────────────────────────────
//
// `POST /admin/secrets/copy` asks `SecretCopy` of EACH workspace and, beside it,
// `WorkspaceManage` (the ring behind the reveal route's `WorkspaceAdmin` guard). The
// shipped check `SecretCopy` is differenced against is the door an assume-role session
// opens through: `may_act_as`'s staff term, a grant holding `ManageOrgSettings` over
// the org (the Global Owner holds every capability). The ring may only restate it.

/// `may_act_as`'s staff term, over the loader's facts.
fn may_start_an_assume_session(facts: &PrincipalFacts) -> bool {
    facts.is_global_owner
        || facts
            .platform
            .as_ref()
            .is_some_and(|p| p.grants(Cap::ManageOrgSettings, org()))
}

#[test]
fn secret_copy_ring_matches_the_assume_role_staff_door_across_the_workspace_caller_shapes() {
    let ws = Resource::workspace(ws_id(), org());
    for s in scenarios() {
        let expected = may_start_an_assume_session(&s.facts);
        let actual = allows(&s.facts, Action::SecretCopy, &ws);
        assert_eq!(
            actual, expected,
            "ring drift for SecretCopy — scenario {:?}: the assume-role door says \
             {expected}, the model says {actual}",
            s.name
        );
    }
}

#[test]
fn secret_copy_refuses_every_tenant_shape_and_what_the_assume_door_cannot_see() {
    let ws = Resource::workspace(ws_id(), org());
    let base = || PrincipalFacts {
        user_id: user(),
        ..Default::default()
    };

    // A customer's own owner or admin of both orgs: v1 is staff-only.
    let officer = PrincipalFacts {
        owned_orgs: vec![org()],
        admin_orgs: vec![org()],
        member_orgs: vec![org()],
        ..base()
    };
    assert!(
        allows(&officer, Action::WorkspaceManage, &ws),
        "they reveal by hand"
    );
    assert!(
        !allows(&officer, Action::SecretCopy, &ws),
        "but may not copy"
    );

    // An App Operator holds a grant row and no `ManageOrgSettings`.
    let operator = PrincipalFacts {
        platform: Some(PlatformStanding::from_role(
            PlatformRole::AppOperator,
            Scope::All,
        )),
        ..base()
    };
    assert!(!allows(&operator, Action::SecretCopy, &ws));

    // A Global Admin whose scope names other orgs only.
    let elsewhere = PrincipalFacts {
        platform: Some(PlatformStanding::from_role(
            PlatformRole::GlobalAdmin,
            Scope::Orgs(vec![Uuid::from_u128(2)]),
        )),
        ..base()
    };
    assert!(!allows(&elsewhere, Action::SecretCopy, &ws));

    // A Global Admin scoped to this org holds it, and so does one over every org.
    for scope in [Scope::Orgs(vec![org()]), Scope::All] {
        let staff = PrincipalFacts {
            platform: Some(PlatformStanding::from_role(
                PlatformRole::GlobalAdmin,
                scope,
            )),
            ..base()
        };
        assert!(allows(&staff, Action::SecretCopy, &ws));
        assert!(
            allows(&staff, Action::WorkspaceManage, &ws),
            "and reveals by hand"
        );
    }
}

#[test]
fn a_copy_needs_the_reveal_half_too_so_a_staff_member_of_the_org_copies_nothing_from_it() {
    // The ring alone admits this caller (staff reach never reads membership); the
    // reveal ring does not (a real plain member is a member, not the synthetic
    // owner an assume session gives). The route needs both, so it refuses.
    let ws = Resource::workspace(ws_id(), org());
    let staff_member = PrincipalFacts {
        user_id: user(),
        platform: Some(PlatformStanding::from_role(
            PlatformRole::GlobalAdmin,
            Scope::All,
        )),
        member_orgs: vec![org()],
        ..Default::default()
    };
    assert!(allows(&staff_member, Action::SecretCopy, &ws));
    assert!(!allows(&staff_member, Action::WorkspaceManage, &ws));
}
