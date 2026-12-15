//! The device principal: one action, on the apps it was granted, and nothing
//! else — and no other principal holds that action.

use uuid::Uuid;

use super::KioskDeviceReach;
use crate::{Action, EnvFacet, PrincipalFacts, Resource, ServiceAccountStanding, allows};

fn org() -> Uuid {
    Uuid::from_u128(1)
}
fn other_org() -> Uuid {
    Uuid::from_u128(2)
}
fn granted_app() -> Uuid {
    Uuid::from_u128(10)
}
fn ungranted_app() -> Uuid {
    Uuid::from_u128(11)
}

fn device() -> KioskDeviceReach {
    KioskDeviceReach {
        device_id: Uuid::from_u128(100),
        org_id: org(),
        apps: vec![granted_app()],
    }
}

/// Every resource shape a decision could name, with whether a device may call
/// into it: only its own org's granted app, at production.
fn shapes() -> Vec<(&'static str, Resource, bool)> {
    vec![
        ("granted app", Resource::app(granted_app(), org()), true),
        (
            "granted app, production named",
            Resource::app(granted_app(), org()).in_environment(EnvFacet::Production),
            true,
        ),
        (
            "granted app, staging",
            Resource::app(granted_app(), org()).in_environment(EnvFacet::Staging),
            false,
        ),
        (
            "granted app, a sandbox",
            Resource::app(granted_app(), org()).in_environment(EnvFacet::Sandbox {
                created_by_token: None,
            }),
            false,
        ),
        (
            "ungranted app",
            Resource::app(ungranted_app(), org()),
            false,
        ),
        // The same app id under another org: the org is the fence, not the id.
        (
            "another org's app",
            Resource::app(granted_app(), other_org()),
            false,
        ),
        ("its org", Resource::org(org()), false),
        ("another org", Resource::org(other_org()), false),
        ("the platform", Resource::platform(), false),
    ]
}

/// The sweep that makes "never an org-admin route, never device or worker
/// management" a property of the model: over every action and every shape,
/// the device holds exactly `KioskDeviceCall` on its granted app.
#[test]
fn a_device_holds_one_action_on_its_granted_apps_and_nothing_else() {
    let device = device();
    for action in Action::ALL {
        for (name, resource, callable) in shapes() {
            let expected = action == Action::KioskDeviceCall && callable;
            assert_eq!(
                device.allows(action, &resource),
                expected,
                "{action:?} on {name}"
            );
        }
    }
}

/// The differential: the model against the gate's shipped rule — the app is of
/// the device's org, a grant row names it, and the call is production —
/// across every combination of the three.
#[test]
fn the_model_agrees_with_the_gates_shipped_rule() {
    for combo in 0..8u8 {
        let (same_org, granted, production) = (combo & 1 != 0, combo & 2 != 0, combo & 4 != 0);
        let shipped = same_org && granted && production;
        assert_eq!(
            device().allows(
                Action::KioskDeviceCall,
                &shipped_rule_resource(same_org, granted, production)
            ),
            shipped,
            "same_org={same_org} granted={granted} production={production}"
        );
    }
}

/// The app the differential asks about: granted or not, of the device's org or
/// another, in production or staging.
fn shipped_rule_resource(same_org: bool, granted: bool, production: bool) -> Resource {
    let app = if granted {
        granted_app()
    } else {
        ungranted_app()
    };
    let app_org = if same_org { org() } else { other_org() };
    let resource = Resource::app(app, app_org);
    if production {
        resource
    } else {
        resource.in_environment(EnvFacet::Staging)
    }
}

/// The same, through [`allows`] — the one door every decision goes through:
/// a device's facts decide by its reach alone, even beside facts that would
/// make a person an owner and a global owner.
#[test]
fn allows_decides_a_device_by_its_reach_alone() {
    let o = org();
    let facts = PrincipalFacts {
        kiosk_device: Some(device()),
        // Nothing beside the reach may widen it.
        owned_orgs: vec![o],
        admin_orgs: vec![o],
        member_orgs: vec![o],
        is_global_owner: true,
        ..Default::default()
    };
    for action in Action::ALL {
        for (name, resource, callable) in shapes() {
            let expected = action == Action::KioskDeviceCall && callable;
            assert_eq!(
                allows(&facts, action, &resource),
                expected,
                "{action:?} on {name}"
            );
        }
    }
}

/// An empty grant list reaches nothing, not "every app".
#[test]
fn a_device_granted_nothing_reaches_nothing() {
    let bare = KioskDeviceReach {
        apps: Vec::new(),
        ..device()
    };
    for (name, resource, _) in shapes() {
        assert!(!bare.allows(Action::KioskDeviceCall, &resource), "{name}");
    }
}

/// No person, service account or staff standing holds the device's action:
/// a session or an API token can never borrow the device door.
#[test]
fn no_person_token_or_staff_standing_holds_the_device_action() {
    let o = org();
    let people = [
        ("nobody", PrincipalFacts::default()),
        (
            "org owner",
            PrincipalFacts {
                owned_orgs: vec![o],
                admin_orgs: vec![o],
                member_orgs: vec![o],
                ..Default::default()
            },
        ),
        (
            "org member",
            PrincipalFacts {
                member_orgs: vec![o],
                app_memberships: vec![granted_app()],
                ..Default::default()
            },
        ),
        (
            "frontline worker with a grant",
            PrincipalFacts {
                frontline_orgs: vec![o],
                app_memberships: vec![granted_app()],
                ..Default::default()
            },
        ),
        (
            "admin service account",
            PrincipalFacts {
                service_account: Some(ServiceAccountStanding {
                    org_id: o,
                    admin: true,
                }),
                ..Default::default()
            },
        ),
        (
            "global owner",
            PrincipalFacts {
                is_global_owner: true,
                ..Default::default()
            },
        ),
    ];
    for (who, facts) in people {
        for (name, resource, _) in shapes() {
            assert!(
                !allows(&facts, Action::KioskDeviceCall, &resource),
                "{who} must not hold the device action on {name}"
            );
        }
    }
}
