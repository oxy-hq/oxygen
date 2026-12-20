//! The three Airdynamic actions against the guards in front of them
//! (`role_guards::{AirdynamicReader, AirdynamicRecorder, AirdynamicRescorer}`),
//! over the parent module's caller shapes. Each action reuses a ring, so each
//! must decide as that ring's own action does, and never where its shipped
//! guard would not.

use oxy_authz::{Action, Resource, allows};
use uuid::Uuid;

use entity::org_members::OrgRole;

use super::{org, scenarios};

fn workspace() -> Resource {
    Resource::workspace(Uuid::from_u128(700), org())
}

/// `AirdynamicReader`'s shipped term is the workspace middleware's admission,
/// which it reads back as the org membership the middleware attached: a real
/// member of the workspace's org, or an assume-session override (the same term
/// the record test's `legacy` states, without the role above Viewer reading does
/// not need). The model may only subtract from it. Its decision is the `Read`
/// ring over the workspace, which must also answer as reading its org does.
///
/// That second comparison is a WORKSPACE resource against its ORG resource, so
/// it holds only while `scenarios()` carries no workspace-scoped token: a token's
/// ceiling is read per resource (`TokenReach::ceiling_for`). A grant naming this
/// workspace reaches the workspace and not the org, so such a token may read
/// Airdynamic while `OrgRead` on the org refuses it; that is the token's own
/// workspace, which the middleware already admitted it to. A grant naming another
/// workspace reaches neither. A scenario with a workspace grant needs its own oracle.
#[test]
fn airdynamic_read_matches_the_workspace_read_guard() {
    let ws = workspace();
    let org_resource = Resource::org(org());
    for s in scenarios() {
        let read = allows(&s.facts, Action::AirdynamicRead, &ws);
        assert_eq!(
            read,
            allows(&s.facts, Action::OrgRead, &org_resource),
            "ring drift — scenario {:?}: reading Airdynamic and reading the org disagree",
            s.name
        );
        let legacy = s.ctx_override || s.facts.member_orgs.contains(&org());
        assert!(
            !read || legacy,
            "scenario {:?}: the model allows reading where the shipped guard would not",
            s.name
        );
    }
}

/// `AirdynamicRecorder` is `contributor_verdict`, `WorkspaceEditor`'s term: a
/// real member, or an assume-session override. The action sits on the
/// `WorkspaceEdit` ring.
#[test]
fn airdynamic_record_ring_matches_the_workspace_edit_guard() {
    let ws = workspace();
    for s in scenarios() {
        let record = allows(&s.facts, Action::AirdynamicRecord, &ws);
        let edit = allows(&s.facts, Action::WorkspaceEdit, &ws);
        assert_eq!(record, edit, "ring drift — scenario {:?}", s.name);
        let legacy = s.ctx_override || s.facts.member_orgs.contains(&org());
        assert!(
            !record || legacy,
            "scenario {:?}: the model allows recording where the shipped guard would not",
            s.name
        );
    }
}

/// `AirdynamicRescorer` is `admin_verdict`, `WorkspaceAdmin`'s term: effective
/// role Owner or Admin, or an assume-session override. The action sits on the
/// `WorkspaceAdmin` ring, beside `ExperimentAbort`.
#[test]
fn airdynamic_rescore_ring_matches_the_workspace_admin_guard() {
    let ws = workspace();
    for s in scenarios() {
        let rescore = allows(&s.facts, Action::AirdynamicRescore, &ws);
        let manage = allows(&s.facts, Action::WorkspaceManage, &ws);
        assert_eq!(rescore, manage, "ring drift — scenario {:?}", s.name);
        let legacy = matches!(s.ctx_role, OrgRole::Owner | OrgRole::Admin) || s.ctx_override;
        assert!(
            !rescore || legacy,
            "scenario {:?}: the model allows rescoring where the shipped guard would not",
            s.name
        );
    }
}
