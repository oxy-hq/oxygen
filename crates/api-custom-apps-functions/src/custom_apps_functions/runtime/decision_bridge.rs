//! The host side of a decision module's read-only `ctx`: the loaders'
//! `ctx.*` reads reach a [`FunctionHost`] through the same broker channel and
//! host-call task a function's do (`host_call_task`), so a read in a loader is
//! dispatched, gated, traced and noted exactly as a function's.
//!
//! The decision isolate holds only a [`HostCallSender`]; which calls it may
//! send is decided by its ops (`engine::deno::decision_ops`), which build read
//! calls and nothing else.

use std::sync::Arc;

use sentry::SentryFutureExt;
use tokio::sync::mpsc;

use super::host_call::HostCall;
use oxy_custom_apps_runtime::call_trace::InvocationMeters;
use oxy_custom_apps_runtime::function_host::FunctionHost;

/// The isolate's end of a broker channel.
#[derive(Clone)]
pub(crate) struct HostCallSender(pub(super) mpsc::UnboundedSender<HostCall>);

impl HostCallSender {
    /// A channel nobody serves: every call answers "function host
    /// unavailable".
    pub(crate) fn closed() -> Self {
        Self(mpsc::unbounded_channel().0)
    }
}

/// Serve `host` on a broker task of its own until every sender is dropped
/// (the isolate thread ends), then end the host's invocation once. Must be
/// called inside a Tokio runtime.
pub(crate) fn serve_host_calls(host: Arc<dyn FunctionHost>) -> HostCallSender {
    let (tx, mut rx) = mpsc::unbounded_channel::<HostCall>();
    let meters = InvocationMeters::start();
    tokio::spawn(
        async move {
            while let Some(call) = rx.recv().await {
                super::host_call_task::spawn_host_call(call, host.clone(), &meters);
            }
            host.end_of_invocation().await;
        }
        .bind_hub(sentry::Hub::current()),
    );
    HostCallSender(tx)
}
