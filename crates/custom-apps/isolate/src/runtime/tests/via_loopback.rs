//! The topic tests again, every isolate started behind the sandbox wire: a
//! child on a thread of this process, over `UnixStream::pair()`
//! (`runtime::sandbox::loopback`). Each file is the one the direct suite runs,
//! included a second time; only `run`, `launch` and the helpers over them are
//! this module's own, so a topic test reaches the loopback without knowing it.
//!
//! Left out: `op_units` and `span_targets` start no isolate, and
//! `decide_throughput` makes no host call, so the wire has nothing to carry.

// Each topic file is included twice on purpose: once by the direct suite and
// once here, so the one test body runs both ways.
#![allow(clippy::duplicate_mod)]

use super::*;

/// [`runtime::run`](super::super::run), started behind the sandbox wire.
#[allow(clippy::too_many_arguments)]
async fn run(
    artifact_js: String,
    org_id: uuid::Uuid,
    ctx: InvocationCtx,
    req: FnRequest,
    host: Arc<dyn FunctionHost>,
    cancel: tokio::sync::oneshot::Receiver<()>,
    timeout: std::time::Duration,
    logs: Arc<std::sync::Mutex<Vec<LogLine>>>,
    meters: InvocationMeters,
    isolate_span: tracing::Span,
) -> Result<FnResponse, RuntimeError> {
    // bca: suppress(nargs) -- `runtime::run`'s own signature, so the topic
    // tests that call `run` directly go through the loopback unchanged
    run_in(
        launch(),
        artifact_js,
        org_id,
        ctx,
        req,
        host,
        cancel,
        super::super::cpu_time::TimeLimits::for_function(timeout),
        logs,
        meters,
        isolate_span,
    )
    .await
}

/// How this copy of the suite starts an isolate: on a loopback child.
fn launch() -> super::super::launch::Launch<'static> {
    super::super::launch::Launch::Loopback
}

run_helpers!();

#[path = "apps.rs"]
mod apps;
#[path = "attachments_and_notify.rs"]
mod attachments_and_notify;
#[path = "broker_gates.rs"]
mod broker_gates;
#[path = "../call_trace_tests.rs"]
mod call_trace_tests;
#[path = "cpu_limit.rs"]
mod cpu_limit;
#[path = "crypto.rs"]
mod crypto;
#[path = "delivery.rs"]
mod delivery;
#[path = "dropped_run.rs"]
mod dropped_run;
#[path = "events.rs"]
mod events;
#[path = "host_call_failures.rs"]
mod host_call_failures;
#[path = "identity.rs"]
mod identity;
#[path = "limits_and_meters.rs"]
mod limits_and_meters;
#[path = "read_only.rs"]
mod read_only;
#[path = "request.rs"]
mod request;
#[path = "sleep.rs"]
mod sleep;
#[path = "stores.rs"]
mod stores;
