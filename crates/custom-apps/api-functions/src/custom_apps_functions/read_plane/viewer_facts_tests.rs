use oxy_custom_apps::auth::OrgTeamRef;
use oxy_custom_apps_runtime::function_ctx::CtxIdentityKind;
use oxy_surface_core::operating_graph::reach::{Position, Reach};
use uuid::Uuid;

use super::*;

fn facts() -> ViewerFacts {
    let mut env = ResolvedEnv::default();
    env.values.insert("API_KEY".into(), "secret".into());
    ViewerFacts {
        env,
        app_role: Some("viewer".into()),
        org_role: Some("member".into()),
        teams: vec![
            OrgTeamRef {
                id: Uuid::from_u128(2),
                name: "ops".into(),
            },
            OrgTeamRef {
                id: Uuid::from_u128(1),
                name: "sales".into(),
            },
        ],
        reach: Reach::nowhere(),
        positions: vec![shift_lead(1), shift_lead(2)],
        kind: CtxIdentityKind::User,
    }
}

/// A "Shift lead" held at place `place`.
fn shift_lead(place: u128) -> Position {
    Position {
        id: Uuid::from_u128(100),
        name: "Shift lead".into(),
        scope: "location".into(),
        location_id: Some(Uuid::from_u128(place)),
        org_wide: false,
    }
}

fn who() -> Who<'static> {
    Who {
        user_id: Uuid::from_u128(9),
        email: Some("a@example.com"),
        name: Some("Ada"),
        picture: None,
        token: None,
        sent: Sent {
            method: "POST",
            content_type: Some("application/json"),
        },
    }
}

#[test]
fn the_same_facts_give_the_same_digest_whatever_the_team_order() {
    let mut reordered = facts();
    reordered.teams.reverse();
    assert_eq!(facts().digest(&who()), reordered.digest(&who()));
}

/// Every fact a run sees moves the digest: a role, team, reach, secret,
/// display, credential or request change is another viewer (rule 2).
#[test]
fn the_same_positions_give_the_same_digest_whatever_the_order() {
    let mut reordered = facts();
    reordered.positions.reverse();
    assert_eq!(facts().digest(&who()), reordered.digest(&who()));
}

#[test]
fn every_fact_a_run_sees_moves_the_digest() {
    let base = facts().digest(&who());
    let changed: Vec<(&str, ViewerFacts)> = vec![
        (
            "app role",
            ViewerFacts {
                app_role: Some("admin".into()),
                ..facts()
            },
        ),
        (
            "org role",
            ViewerFacts {
                org_role: None,
                ..facts()
            },
        ),
        (
            "teams",
            ViewerFacts {
                teams: Vec::new(),
                ..facts()
            },
        ),
        (
            "reach",
            ViewerFacts {
                reach: Reach::everywhere("member", vec![Uuid::from_u128(3)]),
                ..facts()
            },
        ),
        (
            "positions",
            ViewerFacts {
                positions: Vec::new(),
                ..facts()
            },
        ),
        (
            "a position's place",
            ViewerFacts {
                positions: vec![shift_lead(1), shift_lead(3)],
                ..facts()
            },
        ),
        (
            "a position's name",
            ViewerFacts {
                positions: vec![
                    Position {
                        name: "Cashier".into(),
                        ..shift_lead(1)
                    },
                    shift_lead(2),
                ],
                ..facts()
            },
        ),
        (
            "kind",
            ViewerFacts {
                kind: CtxIdentityKind::System,
                ..facts()
            },
        ),
        (
            "device",
            ViewerFacts {
                kind: CtxIdentityKind::Device,
                ..facts()
            },
        ),
        ("secret", {
            let mut f = facts();
            f.env.values.insert("API_KEY".into(), "rotated".into());
            f
        }),
        ("fallback", {
            let mut f = facts();
            f.env.read_through_fallback.insert("API_KEY".into());
            f
        }),
        ("shared", {
            let mut f = facts();
            f.env.shared_secrets.insert("API_KEY".into());
            f
        }),
    ];
    for (what, f) in changed {
        assert_ne!(f.digest(&who()), base, "a {what} change is another viewer");
    }
    let others = [
        Who {
            user_id: Uuid::from_u128(10),
            ..who()
        },
        Who {
            email: None,
            ..who()
        },
        Who {
            name: Some("Bea"),
            ..who()
        },
        Who {
            picture: Some("p.png"),
            ..who()
        },
        Who {
            token: Some(Uuid::from_u128(11)),
            ..who()
        },
        Who {
            sent: Sent {
                method: "GET",
                ..who().sent
            },
            ..who()
        },
        Who {
            sent: Sent {
                content_type: Some("text/plain"),
                ..who().sent
            },
            ..who()
        },
    ];
    for other in others {
        assert_ne!(facts().digest(&other), base, "{other:?}");
    }
}

#[test]
fn no_field_can_be_read_as_its_neighbour() {
    let split = |email, name| {
        facts().digest(&Who {
            email: Some(email),
            name: Some(name),
            ..who()
        })
    };
    assert_ne!(split("ab", "c"), split("a", "bc"));
}
