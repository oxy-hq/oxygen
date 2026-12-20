//! Explain never disagrees with `allows()`, and its reasons are the ones the model's
//! rings give.

use crate::explain::{held, only, without};
use crate::*;
use uuid::Uuid;

fn org() -> Uuid {
    Uuid::from_u128(1)
}
fn other_org() -> Uuid {
    Uuid::from_u128(2)
}
fn workspace_id() -> Uuid {
    Uuid::from_u128(30)
}
fn app_id() -> Uuid {
    Uuid::from_u128(40)
}
fn person() -> PrincipalFacts {
    PrincipalFacts {
        user_id: Uuid::from_u128(100),
        ..Default::default()
    }
}
fn member() -> PrincipalFacts {
    PrincipalFacts {
        member_orgs: vec![org()],
        ..person()
    }
}
fn owner() -> PrincipalFacts {
    PrincipalFacts {
        owned_orgs: vec![org()],
        admin_orgs: vec![org()],
        member_orgs: vec![org()],
        ..person()
    }
}
fn global_admin() -> Option<PlatformStanding> {
    Some(PlatformStanding::from_role(
        PlatformRole::GlobalAdmin,
        Scope::All,
    ))
}
fn resources() -> Vec<Resource> {
    vec![
        Resource::platform(),
        Resource::org(org()),
        Resource::org(other_org()),
        Resource::workspace(workspace_id(), org()),
        Resource::app(app_id(), org()),
        Resource::app_with_visibility(app_id(), org(), true),
    ]
}
fn shapes() -> Vec<PrincipalFacts> {
    vec![
        person(),
        member(),
        owner(),
        PrincipalFacts {
            platform: global_admin(),
            ..person()
        },
        PrincipalFacts {
            platform: global_admin(),
            ..owner()
        },
        PrincipalFacts {
            platform: global_admin(),
            ..member()
        },
        PrincipalFacts {
            is_global_owner: true,
            ..person()
        },
        PrincipalFacts {
            partners: vec![PartnerStanding {
                partner_id: Uuid::from_u128(900),
                client_orgs: vec![org()],
                caps: vec![Cap::ManageApps, Cap::ManageMembers],
            }],
            ..person()
        },
        PrincipalFacts {
            member_orgs: vec![org()],
            app_memberships: vec![app_id()],
            app_admin_memberships: vec![app_id()],
            ws_admin_override: vec![workspace_id()],
            factory_workspaces: vec![workspace_id()],
            ..person()
        },
        PrincipalFacts {
            frontline_orgs: vec![org()],
            frontline_workspace_grants: vec![workspace_id()],
            app_memberships: vec![app_id()],
            ..person()
        },
        PrincipalFacts {
            service_account: Some(ServiceAccountStanding {
                org_id: org(),
                admin: true,
            }),
            ..person()
        },
        PrincipalFacts {
            token: Some(TokenReach::unrestricted()),
            ..owner()
        },
    ]
}

#[test]
fn the_verdict_is_allows_for_every_action_shape_and_resource() {
    for facts in shapes() {
        for action in Action::ALL {
            for resource in resources() {
                let got = explain(&facts, action, &resource);
                assert_eq!(
                    got.allowed,
                    allows(&facts, action, &resource),
                    "{action:?} on {:?}",
                    resource.kind
                );
                // A reason only ever names a group the person holds.
                for group in got
                    .necessary
                    .iter()
                    .chain(&got.sufficient)
                    .chain(&got.blocked_by)
                {
                    assert!(got.holds.contains(group));
                }
                // An allow has no blockers and a deny has no reasons to be allowed.
                if got.allowed {
                    assert!(got.blocked_by.is_empty());
                } else {
                    assert!(got.necessary.is_empty() && got.sufficient.is_empty());
                }
            }
        }
    }
}

#[test]
fn every_necessary_group_really_flips_and_every_sufficient_group_really_allows() {
    for facts in shapes() {
        for action in Action::ALL {
            for resource in resources() {
                let got = explain(&facts, action, &resource);
                for group in &got.necessary {
                    assert!(!allows(&without(&facts, *group), action, &resource));
                }
                for group in &got.sufficient {
                    assert!(allows(&only(&facts, *group), action, &resource));
                }
            }
        }
    }
}

/// Every field of `PrincipalFacts` is in a group. Building the struct with no `..`
/// breaks the compile when a field is added; the checks below break the run when a
/// field is added but never cleared.
fn everything() -> PrincipalFacts {
    PrincipalFacts {
        user_id: Uuid::from_u128(100),
        owned_orgs: vec![org()],
        admin_orgs: vec![org()],
        member_orgs: vec![org()],
        partners: vec![PartnerStanding {
            partner_id: Uuid::from_u128(900),
            client_orgs: vec![org()],
            caps: vec![Cap::ManageApps],
        }],
        ws_admin_override: vec![workspace_id()],
        factory_workspaces: vec![workspace_id()],
        app_memberships: vec![app_id()],
        frontline_orgs: vec![org()],
        frontline_workspace_grants: vec![workspace_id()],
        service_account: Some(ServiceAccountStanding {
            org_id: org(),
            admin: false,
        }),
        app_admin_memberships: vec![app_id()],
        platform: global_admin(),
        is_global_owner: true,
        token: Some(TokenReach::unrestricted()),
        kiosk_device: Some(KioskDeviceReach {
            device_id: Uuid::from_u128(5),
            org_id: org(),
            apps: vec![app_id()],
        }),
    }
}

#[test]
fn every_fact_is_in_a_group_and_each_group_clears_alone() {
    let all = everything();
    assert_eq!(held(&all).len(), FactGroup::ALL.len());
    for group in FactGroup::ALL {
        let rest = held(&without(&all, group));
        assert!(!rest.contains(&group), "{group:?} was not cleared");
        assert_eq!(rest.len(), FactGroup::ALL.len() - 1, "{group:?}");
        assert_eq!(held(&only(&all, group)), vec![group], "{group:?}");
    }
}

#[test]
fn group_ids_are_unique_and_labelled() {
    let ids: std::collections::HashSet<_> = FactGroup::ALL.iter().map(|g| g.as_str()).collect();
    assert_eq!(ids.len(), FactGroup::ALL.len());
    assert!(FactGroup::ALL.iter().all(|g| !g.label().is_empty()));
}

#[test]
fn an_org_owner_is_explained_by_the_owner_group() {
    let got = explain(&owner(), Action::OrgOwnerManage, &Resource::org(org()));
    assert!(got.allowed);
    assert_eq!(got.necessary, vec![FactGroup::OrgOwner]);
    assert_eq!(got.ring, "owner_only");
    assert!(!got.admits.is_empty());
    // The same person elsewhere is a stranger.
    let elsewhere = explain(
        &owner(),
        Action::OrgOwnerManage,
        &Resource::org(other_org()),
    );
    assert!(!elsewhere.allowed);
    assert!(elsewhere.blocked_by.is_empty());
}

#[test]
fn owner_and_global_admin_have_no_necessary_group_and_two_sufficient_ones() {
    let facts = PrincipalFacts {
        platform: global_admin(),
        ..owner()
    };
    let got = explain(&facts, Action::AppAdmin, &Resource::app(app_id(), org()));
    assert!(got.allowed);
    assert!(got.necessary.is_empty(), "{:?}", got.necessary);
    assert_eq!(
        got.sufficient,
        vec![FactGroup::PlatformGrant, FactGroup::OrgAdmin]
    );
}

#[test]
fn staff_standing_is_ignored_inside_an_org_the_person_is_a_plain_member_of() {
    let facts = PrincipalFacts {
        platform: global_admin(),
        ..member()
    };
    let got = explain(&facts, Action::MemberInvite, &Resource::org(org()));
    assert!(!got.allowed);
    assert_eq!(got.blocked_by, vec![FactGroup::OrgMember]);
    assert!(got.holds.contains(&FactGroup::PlatformGrant));
    // Out of the org, the same grant is what allows it.
    let away = explain(&facts, Action::MemberInvite, &Resource::org(other_org()));
    assert!(away.allowed);
    assert_eq!(away.necessary, vec![FactGroup::PlatformGrant]);
}

#[test]
fn a_grant_on_a_restricted_app_needs_both_the_grant_and_membership() {
    let facts = PrincipalFacts {
        member_orgs: vec![org()],
        app_memberships: vec![app_id()],
        ..person()
    };
    let restricted = Resource::app_with_visibility(app_id(), org(), true);
    let got = explain(&facts, Action::AppAccess, &restricted);
    assert!(got.allowed);
    assert_eq!(
        got.necessary,
        vec![FactGroup::OrgMember, FactGroup::AppGrant]
    );
    assert!(got.sufficient.is_empty());
    // An open app needs the membership alone.
    let open = explain(&facts, Action::AppAccess, &Resource::app(app_id(), org()));
    assert_eq!(open.necessary, vec![FactGroup::OrgMember]);
}

#[test]
fn describe_names_this_org_and_the_staff_reach() {
    let facts = PrincipalFacts {
        platform: global_admin(),
        ..owner()
    };
    let here = Resource::org(org());
    let there = Resource::org(other_org());
    assert_eq!(
        FactGroup::OrgOwner.describe(&facts, &here),
        "Owner of this org"
    );
    assert_eq!(
        FactGroup::OrgOwner.describe(&facts, &there),
        "Owner of another org"
    );
    assert_eq!(
        FactGroup::PlatformGrant.describe(&facts, &here),
        "Staff grant: Global Admin over all orgs"
    );
}
