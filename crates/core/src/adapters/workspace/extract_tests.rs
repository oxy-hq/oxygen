//! The rejection's two flavours (moved from
//! `oxy_workspace_runtime::request::workspace_context`'s tests with the type,
//! depth G4b). The extractors' resolution tests stay beside the middleware,
//! which publishes the extensions they read.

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
