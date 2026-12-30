//! The child on a thread of this process, over `UnixStream::pair()`: every
//! frame of the protocol crosses a real socket, and only the thread stands in
//! for a child process (`process`). The runtime's tests run through it as
//! well as directly (`runtime/tests/via_loopback.rs`).

use tokio::sync::{mpsc, oneshot};

use super::super::launch::{Invocation, Started};
use super::{child, parent};
use oxy_custom_apps_runtime::function_ctx::RuntimeError;
use oxy_custom_apps_runtime::isolate_heap::heap_limit_bytes;

/// Start `invocation` on a loopback child: a thread serving the child's side
/// of a socket whose other end this process's parent session holds.
pub(in crate::runtime) async fn start(invocation: Invocation) -> Result<Started, RuntimeError> {
    let internal = |e: std::io::Error| RuntimeError::Internal(format!("sandbox loopback: {e}"));
    let (parent_end, child_end) = std::os::unix::net::UnixStream::pair().map_err(internal)?;
    let Invocation {
        artifact_js,
        ctx_json,
        req,
        logs,
        meters,
        cpu_wanted,
        span,
        // The child has its own; a `Terminate` frame sets it.
        cancelled: _,
        timeout,
    } = invocation;
    let (cpu_tx, cpu_rx) = oneshot::channel();
    let harness = child::Harness {
        cpu_tx: cpu_wanted.then_some(cpu_tx),
        span: span.clone(),
        hub: sentry::Hub::current(),
        report: Default::default(),
        heap_limit: heap_limit_bytes(),
    };
    let hub = sentry::Hub::current();
    std::thread::Builder::new()
        .name("oxy-function-child".into())
        .spawn(move || sentry::Hub::run(hub, || child::serve(child_end, harness)))
        .map_err(internal)?;
    let (call_tx, call_rx) = mpsc::unbounded_channel();
    let (done_tx, done_rx) = oneshot::channel();
    let terminate = parent::start(
        parent_end,
        parent::Invocation {
            artifact_js,
            ctx_json,
            req,
            heap_limit: heap_limit_bytes(),
            timeout,
            call_tx,
            done_tx,
            logs,
            meters,
            span,
            child: None,
            hello: None,
        },
    )
    .map_err(internal)?;
    let cpu = match cpu_wanted {
        true => cpu_rx.await.ok(),
        false => None,
    };
    Ok(Started {
        call_rx,
        done_rx,
        handle: Some(Box::new(terminate)),
        cpu,
        child: None,
    })
}
