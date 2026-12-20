//! The three Airdynamic guards over the request's extensions alone. With no
//! `workspaces::Model` (single-workspace local mode) the model does not apply,
//! so each guard answers its shipped term; the model's half is the
//! differential's (`differential_airdynamic.rs`).

use super::*;
use crate::platform_db::test_support::no_database;
use axum::body::Body;
use axum::http::Request;

fn parts_with_role(role: WorkspaceRole) -> Parts {
    let mut req = Request::builder().body(Body::empty()).unwrap();
    req.extensions_mut().insert(EffectiveWorkspaceRole(role));
    req.into_parts().0
}

async fn reader(role: WorkspaceRole) -> Result<AirdynamicReader, StatusCode> {
    AirdynamicReader::from_request_parts(&mut parts_with_role(role), &no_database()).await
}

async fn recorder(role: WorkspaceRole) -> Result<AirdynamicRecorder, StatusCode> {
    AirdynamicRecorder::from_request_parts(&mut parts_with_role(role), &no_database()).await
}

async fn rescorer(role: WorkspaceRole) -> Result<AirdynamicRescorer, StatusCode> {
    AirdynamicRescorer::from_request_parts(&mut parts_with_role(role), &no_database()).await
}

#[tokio::test]
async fn airdynamic_reader_admits_every_workspace_role() {
    for role in [
        WorkspaceRole::Viewer,
        WorkspaceRole::Member,
        WorkspaceRole::Admin,
        WorkspaceRole::Owner,
    ] {
        assert!(reader(role.clone()).await.is_ok(), "{role:?}");
    }
}

#[tokio::test]
async fn airdynamic_reader_without_the_middleware_is_a_wiring_error() {
    let mut parts = Request::builder()
        .body(Body::empty())
        .unwrap()
        .into_parts()
        .0;
    let err = AirdynamicReader::from_request_parts(&mut parts, &no_database())
        .await
        .unwrap_err();
    assert_eq!(err, StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn airdynamic_recorder_rejects_a_viewer_and_admits_a_member() {
    assert_eq!(
        recorder(WorkspaceRole::Viewer).await.unwrap_err(),
        StatusCode::FORBIDDEN
    );
    assert!(recorder(WorkspaceRole::Member).await.is_ok());
}

#[tokio::test]
async fn airdynamic_rescorer_rejects_a_member_and_admits_an_admin() {
    assert_eq!(
        rescorer(WorkspaceRole::Member).await.unwrap_err(),
        StatusCode::FORBIDDEN
    );
    assert!(rescorer(WorkspaceRole::Admin).await.is_ok());
    assert!(rescorer(WorkspaceRole::Owner).await.is_ok());
}

const ORG: uuid::Uuid = uuid::Uuid::from_u128(0xA);
const OTHER_ORG: uuid::Uuid = uuid::Uuid::from_u128(0xB);

/// The org membership the workspace middleware attaches beside the role, here
/// in `org`.
fn membership_in(org: uuid::Uuid) -> entity::org_members::Model {
    let now = chrono::Utc::now().fixed_offset();
    crate::org_rows::stored_membership(oxy_authz::OrgMembership {
        id: uuid::Uuid::from_u128(0xC1),
        org_id: org,
        user_id: uuid::Uuid::from_u128(0x1),
        role: oxy_authz::OrgRole::Member,
        created_at: now,
        updated_at: now,
    })
}

/// A request the workspace middleware admitted as a Viewer of a workspace in
/// `ORG`, carrying `facts` already loaded, so `reader_verdict` reaches the
/// model through `enforce_guard` (memoized facts are read before any database).
/// `membership` is the org membership the middleware attached, if any.
fn viewer_in_org_workspace_with(
    facts: crate::PrincipalFacts,
    membership: Option<entity::org_members::Model>,
) -> Parts {
    let now = chrono::Utc::now().fixed_offset();
    let mut parts = parts_with_role(WorkspaceRole::Viewer);
    if let Some(membership) = membership {
        parts.extensions.insert(membership);
    }
    parts.extensions.insert(entity::workspaces::Model {
        id: uuid::Uuid::from_u128(0xA1),
        name: "test-ws".into(),
        git_namespace_id: None,
        git_remote_url: None,
        created_at: now,
        updated_at: now,
        path: None,
        last_opened_at: None,
        created_by: None,
        org_id: Some(ORG),
        status: entity::workspaces::WorkspaceStatus::Ready,
        error: None,
        monthly_vlm_budget_micros: None,
        current_revision_id: None,
        default_branch: None,
        repo_subdir: None,
        default_branch_attempted_at: None,
    });
    parts.extensions.insert(facts);
    parts
}

/// [`viewer_in_org_workspace_with`] admitted the way the middleware admits:
/// through a membership in `ORG`.
fn viewer_in_org_workspace(facts: crate::PrincipalFacts) -> Parts {
    viewer_in_org_workspace_with(facts, Some(membership_in(ORG)))
}

fn member_of(org: uuid::Uuid) -> crate::PrincipalFacts {
    crate::PrincipalFacts {
        user_id: uuid::Uuid::from_u128(0x1),
        member_orgs: vec![org],
        ..Default::default()
    }
}

#[tokio::test]
async fn airdynamic_reader_asks_the_model_and_admits_a_member_of_the_org() {
    let mut parts = viewer_in_org_workspace(member_of(ORG));
    assert!(
        AirdynamicReader::from_request_parts(&mut parts, &no_database())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn airdynamic_reader_refuses_where_the_model_does() {
    // Admitted by the middleware, but the model places the caller in no org
    // this workspace belongs to and gives it no staff standing.
    let mut parts = viewer_in_org_workspace(member_of(OTHER_ORG));
    let err = AirdynamicReader::from_request_parts(&mut parts, &no_database())
        .await
        .unwrap_err();
    assert_eq!(err, StatusCode::FORBIDDEN);
}

/// The legacy term is evaluated, not assumed: with no membership attached for
/// the workspace's org, the shipped admission is absent and the guard refuses,
/// even where the model alone would allow.
#[tokio::test]
async fn airdynamic_reader_refuses_without_the_middlewares_membership() {
    let mut parts = viewer_in_org_workspace_with(member_of(ORG), None);
    let err = AirdynamicReader::from_request_parts(&mut parts, &no_database())
        .await
        .unwrap_err();
    assert_eq!(err, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn airdynamic_reader_refuses_a_membership_in_another_org() {
    let mut parts = viewer_in_org_workspace_with(member_of(ORG), Some(membership_in(OTHER_ORG)));
    let err = AirdynamicReader::from_request_parts(&mut parts, &no_database())
        .await
        .unwrap_err();
    assert_eq!(err, StatusCode::FORBIDDEN);
}
