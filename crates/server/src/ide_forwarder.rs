//! The workspace runtime's [`IdeForwarder`] port (depth E10): the workspace
//! middleware's fail-safe relay to the ide node, over the role layer's relay
//! (`oxy_app_core::pods::ide_proxy`). The middleware asks whether to relay and
//! hands the request here; the upstream (`OXY_IDE_UPSTREAM`), the loop guard
//! and the proxy hop are `ide_proxy`'s, exactly as when the middleware called
//! them itself.
//!
//! Self-contained on purpose (it names only `oxy-app-core` and the workspace
//! runtime): the integration groups that mount `workspace_middleware`
//! `#[path]`-include this file, as they include `platform_publisher.rs`, so a
//! test router relays exactly as production does.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use axum::response::Response;
use oxy_app_core::pods::ide_proxy::{self, ForwardReason};
use oxy_workspace_runtime::request::workspace_context::IdeForwarder;

/// Relays through `oxy_app_core::pods::ide_proxy`.
pub struct IdeProxyForwarder;

impl IdeForwarder for IdeProxyForwarder {
    fn fail_safe_upstream(&self, request: &Request<Body>) -> Option<String> {
        let upstream = ide_proxy::ide_upstream()?;
        (!ide_proxy::already_forwarded(request)).then(|| upstream.to_string())
    }

    fn forward_fail_safe<'a>(
        &'a self,
        upstream: &'a str,
        request: Request<Body>,
    ) -> Pin<Box<dyn Future<Output = Response> + Send + 'a>> {
        Box::pin(ide_proxy::forward_to_ide(
            upstream,
            request,
            ForwardReason::FailSafe,
        ))
    }
}

impl IdeProxyForwarder {
    /// The port as the workspace middleware's state holds it.
    pub fn shared() -> Arc<dyn IdeForwarder> {
        Arc::new(Self)
    }
}
