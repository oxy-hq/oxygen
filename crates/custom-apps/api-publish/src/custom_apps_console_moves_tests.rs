//! What a one-shot promote route answers from an [`AppOpError`]: the coded
//! body for a build a sandbox agent token published, and the bare status for
//! everything else. A handler that keeps only `status` answers a bare `409`
//! with no reason — the partner console's promote did.

use axum::response::IntoResponse;

use super::*;
use crate::custom_apps_agent_built::AgentBuilt;

async fn answered(failure: AppOpError) -> (StatusCode, Vec<u8>) {
    let response = PromoteRefusal::from(failure).into_response();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("read the body");
    (status, bytes.to_vec())
}

#[tokio::test]
async fn a_promote_refused_for_a_tokens_build_keeps_its_body() {
    let refused = agent_built::refused(AgentBuilt {
        build_id: "agent-draft-1".into(),
        environment: Some("staging".into()),
        token_id: Uuid::from_u128(0x70),
        token_name: Some("nightly agent".into()),
        minter: Some("minter@oxy.tech".into()),
    });
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.code(), Some("draft_published_by_agent"));
    let message = refused.message.clone();

    let (status, bytes) = answered(refused).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let body: serde_json::Value = serde_json::from_slice(&bytes).expect("a JSON body");
    assert_eq!(body["code"], "draft_published_by_agent");
    assert_eq!(body["error"], "draft_published_by_agent");
    assert_eq!(body["message"], message.as_str());
    assert_eq!(body["build_id"], "agent-draft-1");
    assert_eq!(body["environment"], "staging");
    assert_eq!(body["token_name"], "nightly agent");
    assert_eq!(body["minter"], "minter@oxy.tech");
}

#[tokio::test]
async fn every_other_promote_failure_is_the_bare_status_it_was() {
    for failure in [
        AppOpError::not_found(),
        AppOpError::internal(),
        AppOpError::validation_failed("build validation status is 'pending'"),
    ] {
        let expected = failure.status;
        assert_eq!(failure.code(), None);
        let (status, bytes) = answered(failure).await;
        assert_eq!(status, expected);
        assert!(bytes.is_empty(), "{expected}: no body");
    }
}

/// A production move refused by invariant 1 is answered with its code: the
/// console's Make Live, rollback and promote latest refuse a build staging
/// never served as `409 staging_never_served`.
#[tokio::test]
async fn a_build_staging_never_served_is_refused_with_its_code() {
    let refused = AppOpError::from(PromoteError::Blocked(vec![
        promote::blockers::staging_never_served("sbx-1"),
    ]));
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.code(), Some("staging_never_served"));
    let (status, bytes) = answered(refused).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let body: serde_json::Value = serde_json::from_slice(&bytes).expect("a JSON body");
    assert_eq!(body["code"], "staging_never_served");
    assert_eq!(body["error"], "staging_never_served");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("\"sbx-1\""), "{message}");
}

/// What the routes answered before the move was shared, they still answer:
/// a failed validation is the bare `422`, a missing app the bare `404`.
#[tokio::test]
async fn a_failed_validation_is_still_the_bare_422() {
    for (refused, expected) in [
        (
            PromoteError::Blocked(vec![promote::blockers::validation_not_passed(
                "b-1", "pending",
            )]),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (PromoteError::AppNotFound, StatusCode::NOT_FOUND),
    ] {
        let failure = AppOpError::from(refused);
        assert_eq!(failure.code(), None);
        let (status, bytes) = answered(failure).await;
        assert_eq!(status, expected);
        assert!(bytes.is_empty(), "{expected}: no body");
    }
}

/// A migration the move could not apply keeps its own status — retryable
/// `409`, the author's `422` — under one code.
#[tokio::test]
async fn a_failed_migration_keeps_its_status_under_one_code() {
    let busy = AppOpError::from(PromoteError::Migration(
        oxy_custom_apps::app_migrations::types::MigrationError::Busy,
    ));
    assert_eq!(busy.status, StatusCode::CONFLICT);
    assert_eq!(busy.code(), Some("migration_failed"));
    let (_, bytes) = answered(busy).await;
    let body: serde_json::Value = serde_json::from_slice(&bytes).expect("a JSON body");
    assert_eq!(body["code"], "migration_failed");
}
