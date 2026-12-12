//! The 503 contract of [`WorkspaceManagerMissing`], both flavours. Moved from
//! `oxy`'s `extract_tests.rs` in domain S7-5, when oxy's twin of this type was
//! deleted; `contract_is_unchanged` pins the bytes that
//! `oxy-workspace-runtime`'s `both_missing_rejections_answer_the_same_503`
//! compared between the two copies until then.

use super::*;

/// The boundary-miss 503 has to speak the protocol the frontend listens on.
///
/// `shouldRetryWorkspaceQuery` keys the 24-retry spinner off
/// `x-oxy-unavailable: workspace-materializing`. This response carried only
/// `x-oxy-needs-recompile`, which nothing in the frontend reads, so it took
/// the three-retry path and surfaced as a generic load failure — for a
/// workspace whose compile had already been enqueued.
#[test]
fn the_boundary_miss_503_asks_the_frontend_to_wait() {
    let workspace_id = Uuid::new_v4();
    let response = WorkspaceManagerMissing {
        needs_recompile: Some(workspace_id),
    }
    .into_response();

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.headers().get("x-oxy-unavailable").unwrap(),
        "workspace-materializing"
    );
    assert_eq!(response.headers().get("retry-after").unwrap(), "5");
    assert_eq!(
        response.headers().get("x-oxy-needs-recompile").unwrap(),
        &workspace_id.to_string()
    );
}

/// The other flavour is not transient — the workspace path or config.yml is
/// unreachable and retrying changes nothing. Asking for a spinner there
/// would hide a real fault behind two minutes of polling.
#[test]
fn the_unreachable_workspace_503_does_not_ask_the_frontend_to_wait() {
    let response = WorkspaceManagerMissing {
        needs_recompile: None,
    }
    .into_response();

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(response.headers().get("x-oxy-unavailable").is_none());
    assert!(response.headers().get("retry-after").is_none());
}

/// Generic 503 — no header, no workspace_id in the body — so legacy
/// behavior is preserved when the workspace genuinely has no path.
#[test]
fn rejection_not_available_has_no_recompile_header() {
    let response = WorkspaceManagerMissing {
        needs_recompile: None,
    }
    .into_response();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        response.headers().get("x-oxy-needs-recompile").is_none(),
        "legacy NotAvailable must not carry the recompile header"
    );
}

/// Serve-mode short-circuit carries the `X-Oxy-Needs-Recompile`
/// header keyed by workspace_id so the FE can route the toast and
/// reload-after-compile UX accordingly.
#[test]
fn rejection_needs_recompile_carries_workspace_header() {
    let workspace_id = Uuid::new_v4();
    let response = WorkspaceManagerMissing {
        needs_recompile: Some(workspace_id),
    }
    .into_response();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let header = response
        .headers()
        .get("x-oxy-needs-recompile")
        .expect("NeedsRecompile rejection must set the header");
    assert_eq!(header.to_str().unwrap(), workspace_id.to_string());
}

/// The whole response, both flavours, as literals: status, every header and
/// the JSON body. Until domain S7-5 the contract existed twice and a test
/// compared the copies; with one copy left, the frontend's side of it is
/// written out here, so an edit to the body or a header fails a test.
#[tokio::test]
async fn contract_is_unchanged() {
    async fn parts(response: Response) -> (StatusCode, Vec<(String, String)>, serde_json::Value) {
        let (head, body) = response.into_parts();
        let mut headers: Vec<(String, String)> = head
            .headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or_default().to_string()))
            .collect();
        headers.sort();
        let body = axum::body::to_bytes(body, usize::MAX).await.expect("body");
        let body = serde_json::from_slice(&body).expect("a JSON body");
        (head.status, headers, body)
    }
    let header = |k: &str, v: &str| (k.to_string(), v.to_string());

    let workspace_id = Uuid::new_v4();
    let (status, headers, body) = parts(
        WorkspaceManagerMissing {
            needs_recompile: Some(workspace_id),
        }
        .into_response(),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        headers,
        vec![
            header("content-type", "application/json"),
            header("retry-after", "5"),
            header("x-oxy-needs-recompile", &workspace_id.to_string()),
            header("x-oxy-unavailable", "workspace-materializing"),
        ]
    );
    assert_eq!(
        body,
        serde_json::json!({
            "error": "Workspace has no current compiled revision on this replica. A compile has been enqueued; please retry shortly.",
            "workspace_id": workspace_id,
            "needs_recompile": true,
        })
    );

    let (status, headers, body) = parts(
        WorkspaceManagerMissing {
            needs_recompile: None,
        }
        .into_response(),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(headers, vec![header("content-type", "application/json")]);
    assert_eq!(
        body,
        serde_json::json!({
            "error": "Workspace configuration is not available. Check that the workspace path is accessible and config.yml is valid."
        })
    );
}
