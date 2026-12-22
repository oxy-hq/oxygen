//! Airdynamic's read routes behind the `/api` auth stack as served: a caller with no
//! credential is 401 before the workspace middleware or the `AirdynamicReader` guard runs.
//! What a role may read past that is `oxy-api-airdynamic`'s route tests.

use axum::Router;
use axum::http::StatusCode;

fn airdynamic_api() -> Router {
    let routes = oxy_api_airdynamic::workspace_routes(
        crate::workspace_ports::platform_db(),
        oxy_server::runtime_host::task_queue(),
        oxy_server::runtime_host::decision_ports().apps,
    );
    oxy_server::router::api_auth_layers(Router::new().nest("/{workspace_id}", routes))
}

#[tokio::test]
async fn airdynamic_reads_without_a_credential_are_401() {
    // A real workspace with auth configured, so the request reaches past the auth stack's
    // guest fallback to its credential check.
    let fx = super::fixture().await;
    let ws = fx.workspace_id;
    for leaf in [
        "",
        "/toy",
        "/toy/scores",
        "/toy/coverage",
        "/toy/checks?run=r",
    ] {
        let path = format!("/{ws}/airdynamic/worlds{leaf}");
        let (status, body) = super::call(airdynamic_api(), "GET", &path, &[], None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}: {body}");
    }
}
