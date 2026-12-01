//! `role_guards`' tests, in their own file to keep the module under the size
//! limit (`bca.toml`).

use super::*;
use crate::platform_db::test_support::no_database;
use axum::body::Body;
use axum::http::Request;

fn make_parts_with<T: Clone + Send + Sync + 'static>(ext: T) -> Parts {
    let mut req = Request::builder().body(Body::empty()).unwrap();
    req.extensions_mut().insert(ext);
    req.into_parts().0
}

fn make_ctx(role: OrgRole) -> OrgContext {
    let now = chrono::Utc::now().fixed_offset();
    let org_id = uuid::Uuid::new_v4();
    OrgContext {
        org: entity::organizations::Model {
            id: org_id,
            name: "test".into(),
            slug: "test".into(),
            logo: None,
            logo_content_type: None,
            created_at: now,
            updated_at: now,
        },
        membership: entity::org_members::Model {
            id: uuid::Uuid::new_v4(),
            org_id,
            user_id: uuid::Uuid::new_v4(),
            role,
            created_at: now,
            updated_at: now,
        },
        // Tests construct a real membership; the synthetic-Owner fallback
        // path in `org_context.rs` is exercised separately. Keep `false`
        // unless a test explicitly wants to assert override semantics.
        is_global_override: false,
    }
}

fn make_workspace(created_by: Option<uuid::Uuid>) -> entity::workspaces::Model {
    let now = chrono::Utc::now().fixed_offset();
    entity::workspaces::Model {
        id: uuid::Uuid::new_v4(),
        name: "test-ws".into(),
        git_namespace_id: None,
        git_remote_url: None,
        created_at: now,
        updated_at: now,
        path: None,
        last_opened_at: None,
        created_by,
        org_id: None,
        status: entity::workspaces::WorkspaceStatus::Ready,
        error: None,
        monthly_vlm_budget_micros: None,
        current_revision_id: None,
        default_branch: None,
        repo_subdir: None,
        default_branch_attempted_at: None,
    }
}

#[tokio::test]
async fn org_owner_admits_owner() {
    let mut parts = make_parts_with(make_ctx(OrgRole::Owner));
    assert!(
        OrgOwner::from_request_parts(&mut parts, &no_database())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn org_owner_rejects_admin() {
    let mut parts = make_parts_with(make_ctx(OrgRole::Admin));
    let err = OrgOwner::from_request_parts(&mut parts, &no_database())
        .await
        .unwrap_err();
    assert_eq!(err, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn org_admin_admits_admin_and_owner() {
    let mut p1 = make_parts_with(make_ctx(OrgRole::Owner));
    assert!(
        OrgAdmin::from_request_parts(&mut p1, &no_database())
            .await
            .is_ok()
    );
    let mut p2 = make_parts_with(make_ctx(OrgRole::Admin));
    assert!(
        OrgAdmin::from_request_parts(&mut p2, &no_database())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn org_admin_rejects_member() {
    let mut parts = make_parts_with(make_ctx(OrgRole::Member));
    let err = OrgAdmin::from_request_parts(&mut parts, &no_database())
        .await
        .unwrap_err();
    assert_eq!(err, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn workspace_admin_rejects_member() {
    let mut parts = make_parts_with(EffectiveWorkspaceRole(WorkspaceRole::Member));
    let err = WorkspaceAdmin::from_request_parts(&mut parts, &no_database())
        .await
        .unwrap_err();
    assert_eq!(err, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn workspace_admin_admits_admin() {
    let mut parts = make_parts_with(EffectiveWorkspaceRole(WorkspaceRole::Admin));
    assert!(
        WorkspaceAdmin::from_request_parts(&mut parts, &no_database())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn workspace_editor_rejects_viewer() {
    let mut parts = make_parts_with(EffectiveWorkspaceRole(WorkspaceRole::Viewer));
    let err = WorkspaceEditor::from_request_parts(&mut parts, &no_database())
        .await
        .unwrap_err();
    assert_eq!(err, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn workspace_editor_admits_member() {
    let mut parts = make_parts_with(EffectiveWorkspaceRole(WorkspaceRole::Member));
    assert!(
        WorkspaceEditor::from_request_parts(&mut parts, &no_database())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn experiment_pricer_rejects_viewer() {
    let mut parts = make_parts_with(EffectiveWorkspaceRole(WorkspaceRole::Viewer));
    let err = ExperimentPricer::from_request_parts(&mut parts, &no_database())
        .await
        .unwrap_err();
    assert_eq!(err, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn experiment_pricer_admits_member() {
    let mut parts = make_parts_with(EffectiveWorkspaceRole(WorkspaceRole::Member));
    assert!(
        ExperimentPricer::from_request_parts(&mut parts, &no_database())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn experiment_write_back_applier_rejects_viewer() {
    let mut parts = make_parts_with(EffectiveWorkspaceRole(WorkspaceRole::Viewer));
    let err = ExperimentWriteBackApplier::from_request_parts(&mut parts, &no_database())
        .await
        .unwrap_err();
    assert_eq!(err, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn experiment_write_back_applier_admits_member() {
    let mut parts = make_parts_with(EffectiveWorkspaceRole(WorkspaceRole::Member));
    assert!(
        ExperimentWriteBackApplier::from_request_parts(&mut parts, &no_database())
            .await
            .is_ok()
    );
}

#[test]
fn rename_helper_admits_org_owner_and_admin() {
    for role in [OrgRole::Owner, OrgRole::Admin] {
        let ctx = make_ctx(role);
        let ws = make_workspace(None);
        assert!(ensure_org_admin_or_workspace_creator(&ctx, &ws).is_ok());
    }
}

#[test]
fn rename_helper_admits_member_when_creator() {
    let ctx = make_ctx(OrgRole::Member);
    let ws = make_workspace(Some(ctx.membership.user_id));
    assert!(ensure_org_admin_or_workspace_creator(&ctx, &ws).is_ok());
}

#[test]
fn rename_helper_rejects_member_when_not_creator() {
    let ctx = make_ctx(OrgRole::Member);
    let ws = make_workspace(Some(uuid::Uuid::new_v4()));
    let err = ensure_org_admin_or_workspace_creator(&ctx, &ws).unwrap_err();
    assert_eq!(err.0, StatusCode::FORBIDDEN);
}

#[test]
fn rename_helper_rejects_member_when_creator_unknown() {
    let ctx = make_ctx(OrgRole::Member);
    let ws = make_workspace(None);
    let err = ensure_org_admin_or_workspace_creator(&ctx, &ws).unwrap_err();
    assert_eq!(err.0, StatusCode::FORBIDDEN);
}
