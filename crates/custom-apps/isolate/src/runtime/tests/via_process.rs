//! The topic tests again, every isolate started in a sandbox child process:
//! this test binary started again as the child
//! (`runtime::sandbox::process::tests::sandbox_child_entry`), over a real
//! socket, with its OS sandbox applied. Each file is the one the direct suite
//! runs, included a third time; only `run`, `launch` and the helpers over them
//! are this module's own, so a topic test reaches the child without knowing
//! it. A child that cannot start fails the test: this pool fails closed.
//!
//! Left out: `op_units` and `span_targets` start no isolate, and
//! `decide_throughput` makes no host call, so the wire has nothing to carry.

// Each topic file is included three times on purpose: by the direct suite, the loopback and
// once here, so the one test body runs every way.
#![allow(clippy::duplicate_mod)]

use super::*;

/// [`runtime::run`](super::super::run), started in a sandbox child process.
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

/// How this copy of the suite starts an isolate: on a child process.
fn launch() -> super::super::launch::Launch<'static> {
    static SANDBOXES: std::sync::OnceLock<Arc<super::super::sandbox::Sandboxes>> =
        std::sync::OnceLock::new();
    super::super::launch::Launch::Sandbox(
        SANDBOXES.get_or_init(super::super::sandbox::process::tests::sandboxes),
        super::super::warm_pool::global(),
    )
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
