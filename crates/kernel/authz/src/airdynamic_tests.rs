//! The three Airdynamic actions: each reuses a ring that already exists, so its
//! answer is the answer of the action that ring was written for.
//!
//! - [`Action::AirdynamicRead`] — reading a workspace's operating worlds, scores and
//!   records: [`Action::OrgRead`]'s ring (`Read`), asked of the workspace.
//! - [`Action::AirdynamicRecord`] — recording an event or outcome: the
//!   contributor ring, [`Action::WorkspaceEdit`]'s.
//! - [`Action::AirdynamicRescore`] — rescoring a world: the workspace admin ring,
//!   [`Action::WorkspaceManage`]'s.
//!
//! The sweep over every person shape, against the shipped guards, is
//! `oxy-access`'s differential (`differential_airdynamic.rs`).

use uuid::Uuid;

use crate::sandbox_agent::covers;
use crate::{Action, EnvFacet, PrincipalFacts, Resource, SandboxAgentReach, SandboxApp, allows};

const ORG: Uuid = Uuid::from_u128(0xA);
const OTHER_ORG: Uuid = Uuid::from_u128(0xB);
const WS: Uuid = Uuid::from_u128(0xA1);
const APP: Uuid = Uuid::from_u128(0xAA);
const USER: Uuid = Uuid::from_u128(0x1);
const TOKEN: Uuid = Uuid::from_u128(0x70);

const AIRDYNAMIC: [Action; 3] = [
    Action::AirdynamicRead,
    Action::AirdynamicRecord,
    Action::AirdynamicRescore,
];

fn member_of(org: Uuid) -> PrincipalFacts {
    PrincipalFacts {
        user_id: USER,
        member_orgs: vec![org],
        ..Default::default()
    }
}

#[test]
fn airdynamic_actions_ride_existing_rings() {
    assert_eq!(Action::AirdynamicRead.ring(), Action::OrgRead.ring());
    assert_eq!(
        Action::AirdynamicRecord.ring(),
        Action::WorkspaceEdit.ring()
    );
    assert_eq!(
        Action::AirdynamicRescore.ring(),
        Action::WorkspaceManage.ring()
    );
}

#[test]
fn airdynamic_action_ids_are_pinned() {
    assert_eq!(Action::AirdynamicRead.as_str(), "airdynamic_read");
    assert_eq!(Action::AirdynamicRecord.as_str(), "airdynamic_record");
    assert_eq!(Action::AirdynamicRescore.as_str(), "airdynamic_rescore");
    for action in AIRDYNAMIC {
        assert!(Action::ALL.contains(&action), "{action:?} missing from ALL");
    }
}

#[test]
fn airdynamic_reach_is_a_member_of_the_workspace_org() {
    let ws = Resource::workspace(WS, ORG);
    let member = member_of(ORG);
    let outsider = member_of(OTHER_ORG);
    assert!(allows(&member, Action::AirdynamicRead, &ws));
    assert!(allows(&member, Action::AirdynamicRecord, &ws));
    assert!(
        !allows(&member, Action::AirdynamicRescore, &ws),
        "a plain member cannot rescore"
    );
    for action in AIRDYNAMIC {
        assert!(!allows(&outsider, action, &ws), "{action:?}: outsider");
        assert!(
            !allows(&PrincipalFacts::default(), action, &ws),
            "{action:?}: fail closed"
        );
    }
}

/// A sandbox agent token covers no Airdynamic action, on any resource or
/// environment: it builds and checks custom apps, it does not drive a
/// workspace's operating model.
#[test]
fn sandbox_agent_covers_no_airdynamic_action() {
    let reach = SandboxAgentReach {
        token_id: TOKEN,
        apps: vec![SandboxApp {
            app_id: APP,
            org_id: ORG,
            staging: true,
        }],
    };
    let facets = [
        EnvFacet::Production,
        EnvFacet::Staging,
        EnvFacet::Sandbox {
            created_by_token: Some(TOKEN),
        },
        EnvFacet::Sandbox {
            created_by_token: None,
        },
        EnvFacet::NewSandbox,
    ];
    let mut resources = vec![Resource::workspace(WS, ORG), Resource::app(APP, ORG)];
    for facet in facets {
        resources.push(Resource::workspace(WS, ORG).in_environment(facet));
        resources.push(Resource::app(APP, ORG).in_environment(facet));
    }
    for action in AIRDYNAMIC {
        for resource in &resources {
            assert!(!covers(&reach, action, resource), "{action:?} {resource:?}");
        }
    }
}
