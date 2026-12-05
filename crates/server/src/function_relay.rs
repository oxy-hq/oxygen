//! `oxy-api-custom-apps`' [`FunctionRelay`] port (domain S2-j): a function
//! invocation this pod cannot run (nothing promoted, no working copy) replayed
//! to the Factory over [`crate::ide_proxy`], the relay the role middleware uses
//! for an `IdeOnly` route. The upstream, the loop guard and the hop are the
//! relay's, exactly as when the surface called them itself; the answer is
//! stamped as the role middleware stamps a route it forwards.

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{HeaderMap, Request};
use axum::response::Response;
use oxy_api_custom_apps::serve::function_relay::FunctionRelay;
use oxy_surface_core::pods::role_manifest::current_process_role;

use crate::ide_proxy::{self, ForwardReason};

/// Relays through [`crate::ide_proxy`].
pub struct IdeProxyFunctionRelay;

#[async_trait]
impl FunctionRelay for IdeProxyFunctionRelay {
    fn upstream(&self) -> Option<&str> {
        ide_proxy::ide_upstream()
    }

    fn forwarded_once(&self, headers: &HeaderMap) -> bool {
        ide_proxy::forwarded_once(headers)
    }

    async fn forward(
        &self,
        upstream: &str,
        request: Request<Body>,
    ) -> Result<Response, Request<Body>> {
        stamped(ide_proxy::forward_to_ide_opt(upstream, request, ForwardReason::Function).await)
    }
}

/// Only an answer is stamped (`x-oxy-forwarded-via: serve@…`, the Factory's
/// own `x-oxy-served-by` kept): the only trace of the hop a caller or
/// `fleet-assert.sh` has. A request handed back is not an answer.
fn stamped(forwarded: Result<Response, Request<Body>>) -> Result<Response, Request<Body>> {
    forwarded
        .map(|answer| crate::role_middleware::stamp_forwarded_via(answer, current_process_role()))
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderValue, StatusCode};

    use super::*;

    /// Moved from `oxy-api-custom-apps`' `invocation_placement` with the stamp
    /// (domain S2-j): the Factory's answer keeps its status and its own
    /// `served-by`, and names this process as the relay.
    #[test]
    fn a_factory_that_answers_is_relayed_under_this_replicas_name() {
        let mut answer = Response::new(Body::from("from the factory"));
        answer
            .headers_mut()
            .insert("x-oxy-served-by", HeaderValue::from_static("ide@factory#1"));
        let response = stamped(Ok(answer)).expect("an answer");
        assert_eq!(response.status(), StatusCode::OK, "the Factory's status");
        assert_eq!(
            response.headers().get("x-oxy-served-by").unwrap(),
            "ide@factory#1"
        );
        assert!(response.headers().contains_key("x-oxy-forwarded-via"));
    }

    /// A Factory that did not answer hands the request back unstamped, for
    /// the surface to refuse with its own 503.
    #[test]
    fn an_unreachable_factory_hands_the_request_back() {
        let handed_back = stamped(Err(Request::new(Body::empty())));
        assert!(handed_back.is_err());
    }
}
