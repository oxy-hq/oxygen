//! How a run's isolate is started, after admission and before the broker's
//! supervision loop: on a thread of this process (the warm pool), or behind the
//! sandbox wire (`runtime::sandbox`). Either way the loop gets the same three
//! things — the host-call channel, the result, a terminate handle — so it, the
//! capability gate and every other host-call step run unchanged.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tokio::sync::{mpsc, oneshot};

use super::cpu_time::CpuClock;
use super::engine::TerminateHandle;
use super::host_call::HostCall;
use super::isolate_thread::IsolateRun;
use super::warm_pool::{self, Job, WarmPool};
use oxy_custom_apps_runtime::call_trace::InvocationMeters;
use oxy_custom_apps_runtime::function_ctx::{FnRequest, FnResponse, RuntimeError};
use oxy_custom_apps_runtime::log_line::LogLine;

/// Where a run's isolate is started.
pub(super) enum Launch<'a> {
    /// On a thread of this process, from `pool` when it has one ready.
    Pool(&'a Arc<WarmPool>),
    /// Behind the sandbox wire, on a child process from `sandboxes`. A child
    /// that cannot be had falls back to `Pool` (counted), unless the sandbox
    /// fails closed.
    #[cfg(unix)]
    Sandbox(&'a Arc<super::sandbox::Sandboxes>, &'a Arc<WarmPool>),
    /// Behind the sandbox wire, on a child that is a thread of this process
    /// (`sandbox::loopback`): how the runtime's tests run through the wire.
    #[cfg(all(test, unix))]
    Loopback,
}

/// The broker's hold on a child process, beside its terminate handle: the
/// child is killed once the run no longer wants it, and never detached.
pub(super) trait ChildEnd: Send + Sync {
    /// Kill the child now.
    fn kill(&self);
    /// The child reported its result: it may exit on its own, briefly.
    fn reported(&self);
}

/// What starting an isolate takes, whichever way it is started.
pub(super) struct Invocation {
    pub(super) artifact_js: String,
    /// `ctx`, serialized (`isolate_thread::ctx_json`).
    pub(super) ctx_json: String,
    pub(super) req: FnRequest,
    pub(super) logs: Arc<std::sync::Mutex<Vec<LogLine>>>,
    pub(super) meters: InvocationMeters,
    /// Whether the broker enforces a CPU-time limit, and so wants the clock.
    pub(super) cpu_wanted: bool,
    /// Parentless on purpose; see `broker::run_in`.
    pub(super) span: tracing::Span,
    /// Set when the broker terminates the run; read by the ops of an isolate
    /// in this process.
    pub(super) cancelled: Arc<AtomicBool>,
    /// The run's wall-clock timeout, for `ctx.sleep` (`runtime::sleep`). The
    /// broker enforces it; the isolate only refuses a sleep that would pass it.
    pub(super) timeout: std::time::Duration,
}

/// The result channel a started isolate answers on.
pub(super) type DoneRx = oneshot::Receiver<Result<FnResponse, RuntimeError>>;

/// A started isolate, as the supervision loop takes it.
pub(super) struct Started {
    pub(super) call_rx: mpsc::UnboundedReceiver<HostCall>,
    pub(super) done_rx: DoneRx,
    /// `None` when the isolate never came up (it reports why on `done_rx`).
    pub(super) handle: Option<Box<dyn TerminateHandle>>,
    /// The isolate's CPU clock, when it was wanted and can be read.
    pub(super) cpu: Option<CpuClock>,
    /// The child process the isolate runs in, when it runs in one.
    pub(super) child: Option<Box<dyn ChildEnd>>,
}

impl Launch<'_> {
    pub(super) async fn start(self, invocation: Invocation) -> Result<Started, RuntimeError> {
        match self {
            Launch::Pool(pool) => start_on_pool(pool, invocation).await,
            #[cfg(unix)]
            Launch::Sandbox(sandboxes, pool) => match sandboxes.take().await {
                Ok(child) => super::sandbox::start_on_child(child, invocation).await,
                Err(refusal) => match refusal.fallback() {
                    Ok(()) => start_on_pool(pool, invocation).await,
                    Err(error) => Err(error),
                },
            },
            #[cfg(all(test, unix))]
            Launch::Loopback => super::sandbox::loopback::start(invocation).await,
        }
    }
}

/// Start the isolate on a thread of this process.
async fn start_on_pool(pool: &Arc<WarmPool>, inv: Invocation) -> Result<Started, RuntimeError> {
    let (call_tx, call_rx) = mpsc::unbounded_channel::<HostCall>();
    let (done_tx, done_rx) = oneshot::channel();
    let (handle_tx, handle_rx) = oneshot::channel();
    let (cpu_tx, cpu_rx) = oneshot::channel::<CpuClock>();
    // Sentry hubs are per thread: the job carries this invocation's hub onto
    // the isolate thread (see `spawn_cold`). The thread comes from the warm
    // pool when one is ready, and is built here otherwise.
    warm_pool::start_isolate(
        pool,
        Job {
            run: IsolateRun {
                artifact_js: inv.artifact_js,
                ctx_json: inv.ctx_json,
                req: inv.req,
                call_tx,
                cancelled: inv.cancelled,
                logs: inv.logs,
                meters: inv.meters,
                cpu_tx: inv.cpu_wanted.then_some(cpu_tx),
                timeout: inv.timeout,
            },
            handle_tx,
            done_tx,
            hub: sentry::Hub::current(),
            span: inv.span,
        },
    )?;
    // The isolate thread sends its CPU clock before its terminate handle, so
    // once the handle is here the clock is too; an `Err` is a platform with
    // no clock, or an isolate that failed to start.
    let handle = handle_rx
        .await
        .ok()
        .map(|h| Box::new(h) as Box<dyn TerminateHandle>);
    let cpu = match inv.cpu_wanted {
        true => cpu_rx.await.ok(),
        false => None,
    };
    Ok(Started {
        call_rx,
        done_rx,
        handle,
        cpu,
        child: None,
    })
}
