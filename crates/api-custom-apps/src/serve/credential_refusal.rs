//! What the serve tree refuses for the credential alone, before any
//! authentication: a sandbox agent token outside the two shapes it reaches,
//! and the platform checker outside a read.

use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};

/// What this tree refuses for the credential alone, asked first, before any
/// authentication, so nothing after it has to remember either kind exists.
///
/// A sandbox agent token reaches two shapes on this tree, on the product
/// host and naming a `dev-*` sandbox or `staging`: `/fn`, and its sandbox's
/// page. It is refused only for presenting the token, so the refusal is in
/// the token's one body: the `404` that `/fn` answers for an app or a sandbox
/// that is not its own.
///
/// The platform checker (`oxy_custom_apps::app_check`) reads a page: the
/// document and its assets, and the runtime's ready beacon. No form post, no
/// `/fn` call, whatever the environment (staging and production alike):
/// `403`, before anything runs.
pub(super) fn refused_by_credential(
    method: &axum::http::Method,
    headers: &HeaderMap,
    path: &str,
) -> Option<Response> {
    if oxy_custom_apps::sandbox_reach::serve_tree_refuses(
        (method, path),
        headers,
        &oxy_host_dispatch::hosts::current(),
    ) {
        return Some(oxy_surface_core::agent_body::Refusal::not_found().into_response());
    }
    let checker = oxy_authn::token::presents_app_checker(headers);
    (checker && !checker_may(method, path)).then(|| StatusCode::FORBIDDEN.into_response())
}

/// What the platform checker may send on the serve tree: a read (`GET`,
/// `HEAD`), and the runtime's beacon, which is how a page says it is ready.
fn checker_may(method: &axum::http::Method, path: &str) -> bool {
    use axum::http::Method;
    matches!(*method, Method::GET | Method::HEAD)
        || (*method == Method::POST && path.ends_with("/__oxy/beacon"))
}
