//! The child's side: read the invocation, run it on an isolate thread exactly
//! as an isolate thread runs it today (`execute_on_engine`), and relay its
//! calls, its log lines and its result to the parent.
//!
//! Two threads, as in the parent today: the isolate thread runs JS, and this
//! one owns the socket. That is what lets a `Terminate` stop a function stuck
//! in a compute loop, and log lines reach the parent while it spins.
//!
//! The child trusts its parent's frames more than the parent trusts its, but
//! still ends on any it cannot place: a reply to no pending call, a second
//! `Start`, a frame that does not decode.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::AsyncRead;
use tokio::sync::{mpsc, oneshot};

use super::super::BOOTSTRAP_JS;
use super::super::cpu_time::CpuClock;
use super::super::engine::{ActiveEngine, IsolateConfig, JsEngine, TerminateHandle};
use super::super::host_call::HostCall;
use super::super::isolate_thread::{IsolateRun, execute_on_engine};
use super::relay::{ChildRelay, Violation};
use super::wire::{
    self, Direction, Done, Frame, Hello, PROTOCOL_VERSION, SandboxReport, Start, WireError,
    WireHostError, WireLog, WireReply,
};
use super::{Inbound, send, spawn_reader, spawn_writer};
use oxy_custom_apps_runtime::call_trace::InvocationMeters;
use oxy_custom_apps_runtime::function_ctx::{FnRequest, FnResponse, RuntimeError};
use oxy_custom_apps_runtime::host_error::HostError;
use oxy_custom_apps_runtime::log_line::LogLine;

/// How often lines the function logged are sent on while nothing else is.
const LOG_FLUSH: Duration = Duration::from_millis(20);

/// What a child is started with beside its socket. A child process
/// (`child_main`) gets its limits and its sandbox report; the loopback, a
/// thread, can also hand over a CPU clock and a hub in-process.
pub(super) struct Harness {
    /// Where the isolate thread's CPU clock goes, in the loopback. A child
    /// process's parent reads the process's clock instead
    /// (`CpuClock::of_process`).
    pub(super) cpu_tx: Option<oneshot::Sender<CpuClock>>,
    /// The span the isolate thread runs under. None for a child process,
    /// which exports nothing: its parent re-emits its log lines.
    pub(super) span: tracing::Span,
    pub(super) hub: Arc<sentry::Hub>,
    /// The OS sandbox the child applied, sent in `Hello`.
    pub(super) report: SandboxReport,
    /// The heap ceiling the isolate is built with before `Start` arrives, so
    /// a warm child's isolate is ready when it does. A `Start` asking for
    /// another rebuilds it.
    pub(super) heap_limit: Option<usize>,
}

/// Serve one invocation over `stream` on the calling thread, until the run is
/// reported or the parent goes.
pub(super) fn serve(stream: std::os::unix::net::UnixStream, harness: Harness) {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return;
    };
    runtime.block_on(session(stream, harness));
}

async fn session(stream: std::os::unix::net::UnixStream, harness: Harness) {
    let Some((mut read, write)) = split(stream) else {
        return;
    };
    let (out, writer) = spawn_writer(write);
    // Built before `Hello`, so a ready child has its isolate, and the CPU a
    // run is charged for (read from when the parent took the child) is the
    // run's own. Dropped unused if the parent sends nothing.
    let prebuilt = Isolate::prebuild(harness.heap_limit, &harness);
    let isolate = match prebuilt {
        Ok((isolate, built)) => {
            // An error is a thread that could not build its runtime; the run
            // hears so when it starts.
            let _ = built.await;
            Some(isolate)
        }
        Err(_) => None,
    };
    let hello = Frame::Hello(Hello {
        protocol: PROTOCOL_VERSION,
        pid: std::process::id(),
        sandbox: harness.report.clone(),
    });
    let _ = send(&out, &hello);
    let Some(isolate) = isolate else {
        let error = RuntimeError::Internal("failed to spawn isolate thread".into());
        let _ = send(&out, &Frame::Done(Done::of(Err(error), None)));
        drop(out);
        let _ = writer.await;
        return;
    };
    if let Ok(received) = read_invocation(&mut read).await {
        let inbound = spawn_reader(read, Direction::ToChild);
        run(received, harness, isolate, out, inbound).await;
    } else {
        drop(out);
    }
    let _ = writer.await;
}

fn split(
    stream: std::os::unix::net::UnixStream,
) -> Option<(
    tokio::net::unix::OwnedReadHalf,
    tokio::net::unix::OwnedWriteHalf,
)> {
    stream.set_nonblocking(true).ok()?;
    Some(tokio::net::UnixStream::from_std(stream).ok()?.into_split())
}

/// The invocation: `Start`, `Artifact` and `Body`, in that order.
struct Received {
    start: Start,
    artifact: Vec<u8>,
    body: Vec<u8>,
}

async fn read_invocation<R: AsyncRead + Unpin>(read: &mut R) -> Result<Received, Violation> {
    let Frame::Start(start) = next(read).await? else {
        return Err(Violation::OutOfOrder("a frame before Start"));
    };
    let Frame::Artifact(artifact) = next(read).await? else {
        return Err(Violation::OutOfOrder("a frame before Artifact"));
    };
    let Frame::Body(body) = next(read).await? else {
        return Err(Violation::OutOfOrder("a frame before Body"));
    };
    Ok(Received {
        start,
        artifact,
        body,
    })
}

async fn next<R: AsyncRead + Unpin>(read: &mut R) -> Result<Frame, Violation> {
    match wire::read_frame(read, Direction::ToChild).await? {
        Some((frame, _)) => Ok(frame),
        None => Err(Violation::Wire(WireError::Truncated)),
    }
}

type Terminate = <ActiveEngine as JsEngine>::Terminate;
type DoneRx = oneshot::Receiver<Result<FnResponse, RuntimeError>>;

/// Hand the invocation to the isolate thread, and relay until it reports.
async fn run(
    received: Received,
    harness: Harness,
    isolate: Isolate,
    out: mpsc::UnboundedSender<Vec<u8>>,
    inbound: Inbound,
) {
    let (call_tx, calls) = mpsc::unbounded_channel();
    let (handle_tx, handle_rx) = oneshot::channel();
    let (done_tx, done_rx) = oneshot::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let logs = Arc::new(Mutex::new(Vec::new()));
    let meters = InvocationMeters::start();
    let Received {
        start,
        artifact,
        body,
    } = received;
    let job = Job {
        heap_limit: start.limits.heap_limit_bytes.map(|n| n as usize),
        run: IsolateRun {
            artifact_js: String::from_utf8_lossy(&artifact).into_owned(),
            ctx_json: start.ctx,
            req: FnRequest {
                method: start.method,
                headers: start.headers,
                body,
            },
            call_tx,
            cancelled: cancelled.clone(),
            logs: logs.clone(),
            meters: meters.clone(),
            cpu_tx: harness.cpu_tx,
            timeout: std::time::Duration::from_millis(start.limits.timeout_ms),
        },
        handle_tx,
        done_tx,
    };
    let relay = Relay {
        relay: ChildRelay::default(),
        out,
        logs: LogForwarder { logs, sent: 0 },
        handle: None,
        terminate_requested: false,
        cancelled,
        meters,
    };
    // The thread is gone only if it could not build its runtime; it reports
    // nothing then, which the relay hears as a vanished isolate.
    let _ = isolate.0.send(job);
    relay.run(calls, inbound, handle_rx, done_rx).await;
}

/// What the isolate thread runs, once `Start` says what.
struct Job {
    /// The ceiling `Start` asked for.
    heap_limit: Option<usize>,
    run: IsolateRun,
    handle_tx: oneshot::Sender<Terminate>,
    done_tx: oneshot::Sender<Result<FnResponse, RuntimeError>>,
}

/// The isolate thread, waiting for its one job.
struct Isolate(oneshot::Sender<Job>);

impl Isolate {
    /// Start the isolate thread, as `warm_pool` starts a warm one: it builds
    /// its runtime and an isolate with `heap_limit`, says so on the receiver
    /// returned, then waits for the job.
    fn prebuild(
        heap_limit: Option<usize>,
        harness: &Harness,
    ) -> std::io::Result<(Self, oneshot::Receiver<()>)> {
        let (job_tx, job_rx) = oneshot::channel::<Job>();
        let (built_tx, built_rx) = oneshot::channel();
        let span = harness.span.clone();
        let hub = Arc::clone(&harness.hub);
        std::thread::Builder::new()
            .name("oxy-function".into())
            .spawn(move || {
                sentry::Hub::run(hub, || {
                    let _span = span.enter();
                    isolate_thread(heap_limit, built_tx, job_rx);
                })
            })
            .map(|_| (Isolate(job_tx), built_rx))
    }
}

/// Build, wait, run: the isolate thread's body.
fn isolate_thread(
    heap_limit: Option<usize>,
    built_tx: oneshot::Sender<()>,
    job_rx: oneshot::Receiver<Job>,
) {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return;
    };
    let local = tokio::task::LocalSet::new();
    let create = |heap_limit| {
        ActiveEngine::create(IsolateConfig {
            heap_limit,
            bootstrap: BOOTSTRAP_JS,
        })
    };
    let built = local.block_on(&runtime, async { create(heap_limit) });
    let _ = built_tx.send(());
    // Outside any runtime context, so a blocking receive is allowed. An error
    // means the parent sent no invocation.
    let Ok(job) = job_rx.blocking_recv() else {
        return;
    };
    let Job {
        heap_limit: wanted,
        run,
        handle_tx,
        done_tx,
    } = job;
    local.block_on(&runtime, async move {
        let engine = match wanted == heap_limit {
            true => built,
            false => create(wanted),
        };
        let result = match engine {
            Ok(engine) => execute_on_engine(engine, run, handle_tx).await,
            Err(e) => Err(RuntimeError::Internal(format!("bootstrap failed: {e}"))),
        };
        let _ = done_tx.send(result);
    });
}

/// The lines the function logged that the parent has not been sent yet. The
/// buffer is the one `OpContext::log` caps; it is read, never drained, so the
/// cap still holds.
struct LogForwarder {
    logs: Arc<Mutex<Vec<LogLine>>>,
    sent: usize,
}

impl LogForwarder {
    fn flush(&mut self, out: &mpsc::UnboundedSender<Vec<u8>>) {
        let Ok(lines) = self.logs.lock() else {
            return;
        };
        for line in lines.iter().skip(self.sent) {
            let log = Frame::Log(WireLog {
                level: line.level.clone(),
                message: line.message.clone(),
            });
            let _ = send(out, &log);
        }
        self.sent = lines.len();
    }
}

/// The child relay in motion: the isolate's calls out, the parent's replies
/// and terminations in.
struct Relay {
    relay: ChildRelay,
    out: mpsc::UnboundedSender<Vec<u8>>,
    logs: LogForwarder,
    handle: Option<Terminate>,
    /// A `Terminate` that arrived before the isolate's handle did.
    terminate_requested: bool,
    cancelled: Arc<AtomicBool>,
    meters: InvocationMeters,
}

impl Relay {
    /// Relay until the isolate reports or the parent goes. Nothing reaches the
    /// parent before `Ready` but `Done`: calls, lines and the result wait for
    /// the isolate's handle (or its failure to start) to settle first.
    async fn run(
        mut self,
        mut calls: mpsc::UnboundedReceiver<HostCall>,
        mut inbound: Inbound,
        mut handle_rx: oneshot::Receiver<Terminate>,
        mut done_rx: DoneRx,
    ) {
        let mut tick = tokio::time::interval(LOG_FLUSH);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut handle_open = true;
        let mut calls_open = true;
        loop {
            tokio::select! {
                handle = &mut handle_rx, if handle_open => {
                    handle_open = false;
                    self.on_handle(handle.ok());
                }
                frame = inbound.recv() => {
                    if !self.on_inbound(frame) {
                        return self.end();
                    }
                }
                call = calls.recv(), if calls_open && !handle_open => match call {
                    Some(call) => self.forward(call),
                    None => calls_open = false,
                },
                _ = tick.tick(), if !handle_open => {
                    self.logs.flush(&self.out);
                    self.terminate_again();
                }
                done = &mut done_rx, if !handle_open => {
                    let done = done.unwrap_or_else(|_| {
                        Err(RuntimeError::Internal("isolate thread vanished".into()))
                    });
                    // A call sent just before the run ended is still queued:
                    // send it, so the parent counts it as it does today.
                    while let Ok(call) = calls.try_recv() {
                        self.forward(call);
                    }
                    return self.report(done);
                }
            }
        }
    }

    fn on_handle(&mut self, handle: Option<Terminate>) {
        let Some(handle) = handle else {
            // The isolate did not start; its error follows.
            return;
        };
        let _ = send(&self.out, &Frame::Ready);
        if self.terminate_requested {
            handle.terminate();
        }
        self.handle = Some(handle);
    }

    /// A frame from the parent; `false` ends the child.
    fn on_inbound(&mut self, frame: Option<Result<(Frame, usize), WireError>>) -> bool {
        match frame {
            Some(Ok((Frame::Reply { id, reply }, _))) => self.relay.answer(id, reply).is_ok(),
            Some(Ok((Frame::Terminate, _))) => {
                self.terminate();
                true
            }
            // The parent has gone, sent a frame that did not decode, or sent
            // one with no place after `Body`.
            _ => false,
        }
    }

    fn forward(&mut self, call: HostCall) {
        self.logs.flush(&self.out);
        let frame = self.relay.call_frame(call);
        let (Frame::Call { id, .. }, Err(error)) = (&frame, send(&self.out, &frame)) else {
            return;
        };
        // Too large to cross: the call fails, the run goes on.
        let refusal =
            HostError::backend(format!("the call does not fit the sandbox wire: {error}"));
        let _ = self
            .relay
            .answer(*id, WireReply::Error(WireHostError::of(&refusal)));
    }

    fn terminate(&mut self) {
        self.terminate_requested = true;
        self.cancelled.store(true, Ordering::Relaxed);
        if let Some(handle) = &self.handle {
            handle.terminate();
        }
    }

    /// Repeat a `Terminate` until the run reports. V8 can lose one that
    /// lands while no JavaScript runs (deno_core cancels a pending termination
    /// when it turns an exception into an error, and a termination requested
    /// between scripts is not yet "terminating"), and the isolate then spins
    /// on. Asking again costs nothing once it has stopped.
    fn terminate_again(&self) {
        if let (true, Some(handle)) = (self.terminate_requested, &self.handle) {
            handle.terminate();
        }
    }

    /// End the child: stop the isolate, send nothing more.
    fn end(mut self) {
        self.terminate();
    }

    /// The child's last frames: what is left of the log, then the result.
    fn report(mut self, result: Result<FnResponse, RuntimeError>) {
        self.logs.flush(&self.out);
        let init_ms = self.meters.init_ms();
        if let Err(error) = send(&self.out, &Frame::Done(Done::of(result, init_ms))) {
            let error = RuntimeError::Internal(format!(
                "the function's response does not fit the sandbox wire: {error}"
            ));
            let _ = send(&self.out, &Frame::Done(Done::of(Err(error), init_ms)));
        }
    }
}

#[cfg(test)]
#[path = "child_tests.rs"]
mod tests;
