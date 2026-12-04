//! The relay a function invocation takes to the Factory when this pod cannot
//! run it ([`invocation_placement`](super::invocation_placement)): a driven
//! port this crate owns (domain S2-j).
//!
//! The relay itself (the upstream `OXY_IDE_UPSTREAM`, the loop guard, the
//! proxied hop with its metrics and trace propagation, and the
//! `x-oxy-forwarded-via` stamp) is `oxy-server`'s `ide_proxy`, which the role
//! middleware uses for an `IdeOnly` route. `oxy-server` implements this port
//! over it (`IdeProxyFunctionRelay`) and hands it in on
//! [`ServeState`](super::ServeState), so this crate names neither the relay
//! nor telemetry.

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{HeaderMap, Request};
use axum::response::Response;

/// Where an invocation this pod cannot run is replayed. One production
/// implementation, `oxy-server`'s `IdeProxyFunctionRelay`.
#[async_trait]
pub trait FunctionRelay: Send + Sync {
    /// The Factory's base URL, when one is configured.
    fn upstream(&self) -> Option<&str>;

    /// Whether this request already crossed from a replica: forwarding it
    /// again would loop.
    fn forwarded_once(&self, headers: &HeaderMap) -> bool;

    /// Replay `request` to `upstream`. `Ok` is the Factory's answer, stamped
    /// with this process as the relay (`x-oxy-forwarded-via`, as the role
    /// middleware stamps a route it forwards); `Err` hands the request back
    /// when the Factory could not be reached.
    async fn forward(
        &self,
        upstream: &str,
        request: Request<Body>,
    ) -> Result<Response, Request<Body>>;
}
