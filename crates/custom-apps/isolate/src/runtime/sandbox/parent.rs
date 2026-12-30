//! The parent's session with one child: send the invocation, then turn each
//! `Call` into a `HostCall` on the broker's channel and each reply into a
//! frame, until the child reports `Done`, goes quiet, or breaks the protocol.
//!
//! It runs on a task of its own, not inside the broker's loop, so it outlives
//! a run the broker gave up on: host calls still running then finish and are
//! answered, as they are for an isolate thread today.
//!
//! Every frame is hostile. A child that breaks the protocol is killed and its
//! run ends `sandbox_protocol`; one that ends without reporting ends
//! `sandbox_crashed` (or out of memory, when the kernel killed it for that).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sentry::SentryFutureExt;
use tokio::sync::{mpsc, oneshot};

use super::super::host_call::HostCall;
use super::super::launch::ChildEnd;
use super::process::Process;
use super::relay::{ParentRelay, ReplyRx, Violation};
use super::wire::{Direction, Frame, Hello, Limits, Start, WireError};
use super::{FrameTerminate, Inbound, send, spawn_reader, spawn_writer};
use oxy_custom_apps_runtime::call_trace::InvocationMeters;
use oxy_custom_apps_runtime::function_ctx::{FnRequest, FnResponse, RuntimeError};
use oxy_custom_apps_runtime::host_error::HostError;
use oxy_custom_apps_runtime::log_line::LogLine;

/// The invocation a parent sends, and where what comes back goes.
pub(super) struct Invocation {
    pub(super) artifact_js: String,
    pub(super) ctx_json: String,
    pub(super) req: FnRequest,
    pub(super) heap_limit: Option<usize>,
    /// The run's wall-clock timeout, for the child's `ctx.sleep`.
    pub(super) timeout: Duration,
    /// The broker's channel: every call is serviced there, as today.
    pub(super) call_tx: mpsc::UnboundedSender<HostCall>,
    pub(super) done_tx: oneshot::Sender<Result<FnResponse, RuntimeError>>,
    pub(super) logs: Arc<Mutex<Vec<LogLine>>>,
    pub(super) meters: InvocationMeters,
    /// The isolate span, which a child process's log lines are re-emitted
    /// under.
    pub(super) span: tracing::Span,
    /// The child process at the other end; `None` for the loopback, whose
    /// child is a thread that emits its own log lines.
    pub(super) child: Option<Process>,
    /// The child's `Hello`, when the pool already read it.
    pub(super) hello: Option<Hello>,
}

/// How long a session that lost its child's socket waits to hear how the
/// child ended: a dead child is reaped at once; one that is still running
/// closed its socket on purpose and is killed.
const EXIT_WAIT: Duration = Duration::from_secs(2);

/// Start a session over `stream`, whose other end is the child's, and hand
/// back the broker's terminate handle for it. Must be called on a Tokio
/// runtime.
pub(super) fn start(
    stream: std::os::unix::net::UnixStream,
    invocation: Invocation,
) -> std::io::Result<FrameTerminate> {
    stream.set_nonblocking(true)?;
    let (read, write) = tokio::net::UnixStream::from_std(stream)?.into_split();
    let (out, _writer) = spawn_writer(write);
    let inbound = spawn_reader(read, Direction::ToParent);
    let Invocation {
        artifact_js,
        ctx_json,
        req,
        heap_limit,
        timeout,
        call_tx,
        done_tx,
        logs,
        meters,
        span,
        child,
        hello,
    } = invocation;
    let start = Frame::Start(Start {
        ctx: ctx_json,
        method: req.method,
        headers: req.headers,
        limits: Limits {
            heap_limit_bytes: heap_limit.map(|n| n as u64),
            timeout_ms: u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
        },
    });
    // Before the first frame is queued: the child may start on it at once.
    let start_sent = Instant::now();
    let sent = [
        start,
        Frame::Artifact(artifact_js.into_bytes()),
        Frame::Body(req.body),
    ]
    .iter()
    .try_for_each(|frame| send(&out, frame));
    let (replies_tx, replies_rx) = mpsc::unbounded_channel();
    let mut session = Session {
        relay: ParentRelay::default(),
        out: out.clone(),
        replies_tx,
        call_tx,
        done_tx: Some(done_tx),
        logs,
        meters,
        start_sent,
        first_call_at: None,
        span,
        child,
        // Counted here for a child, as `spawn_cold` counts an isolate thread:
        // KEDA scales serve on this gauge.
        _live: oxy_telemetry::metrics::sources::IsolateGuard::enter(),
    };
    let greeted = hello.map_or(Ok(()), |hello| session.relay.hello(&hello));
    match (sent, greeted) {
        (_, Err(violation)) => session.violated(violation),
        (Ok(()), Ok(())) => {
            tokio::spawn(
                session
                    .run(inbound, replies_rx)
                    .bind_hub(sentry::Hub::current()),
            );
        }
        (Err(error), Ok(())) => session.finish(Err(RuntimeError::Internal(format!(
            "the invocation does not fit the sandbox wire: {error}"
        )))),
    }
    Ok(FrameTerminate(out))
}

/// A call's reply as it came from the broker: `Err` when it was dropped.
type BrokerReply = (
    u32,
    Result<Result<serde_json::Value, HostError>, oneshot::error::RecvError>,
);

struct Session {
    relay: ParentRelay,
    out: mpsc::UnboundedSender<Vec<u8>>,
    replies_tx: mpsc::UnboundedSender<BrokerReply>,
    call_tx: mpsc::UnboundedSender<HostCall>,
    done_tx: Option<oneshot::Sender<Result<FnResponse, RuntimeError>>>,
    logs: Arc<Mutex<Vec<LogLine>>>,
    meters: InvocationMeters,
    start_sent: Instant,
    /// When the child's first call arrived. Only tenant code calls, so setup
    /// was over by then, whatever the child's rounded `init_ms` says.
    first_call_at: Option<Instant>,
    span: tracing::Span,
    child: Option<Process>,
    _live: oxy_telemetry::metrics::sources::IsolateGuard,
}

/// Whether the session goes on after a frame.
enum Flow {
    Continue,
    Finished,
    /// The child's socket closed before it reported.
    Ended,
}

impl Session {
    async fn run(
        mut self,
        mut inbound: Inbound,
        mut replies: mpsc::UnboundedReceiver<BrokerReply>,
    ) {
        loop {
            let step = tokio::select! {
                frame = inbound.recv() => self.on_inbound(frame),
                Some((id, reply)) = replies.recv() => self.on_reply(id, reply.ok()),
            };
            match step {
                Ok(Flow::Continue) => {}
                Ok(Flow::Finished) => return,
                Ok(Flow::Ended) => return self.ended().await,
                Err(violation) => return self.violated(violation),
            }
        }
    }

    fn on_inbound(
        &mut self,
        frame: Option<Result<(Frame, usize), WireError>>,
    ) -> Result<Flow, Violation> {
        // A socket that failed (a child that died with frames unread resets
        // it) is a child that ended, not one that broke the protocol.
        let (frame, size) = match frame {
            None | Some(Err(WireError::Io(_))) => return Ok(Flow::Ended),
            Some(frame) => frame?,
        };
        self.relay.count_bytes(size)?;
        match frame {
            Frame::Hello(hello) => self.relay.hello(&hello)?,
            Frame::Ready => self.relay.ready()?,
            Frame::Call { id, call } => self.on_call(id, call)?,
            Frame::Log(log) => {
                let line = self.relay.log(log)?;
                self.on_log(line);
            }
            Frame::Done(done) => {
                let (result, init_ms) = self.relay.done(done)?;
                if let Some(ms) = init_ms {
                    let reported = self.start_sent + Duration::from_millis(u64::from(ms));
                    let entered = self.first_call_at.map_or(reported, |at| reported.min(at));
                    self.meters.mark_tenant_code_entered_at(entered);
                }
                self.finish(result);
                return Ok(Flow::Finished);
            }
            // The reader refuses the parent's own kinds before they get here.
            _ => return Err(Violation::OutOfOrder("a parent's frame")),
        }
        Ok(Flow::Continue)
    }

    /// Hand the call to the broker, and wait for its reply on a task of its
    /// own so the session keeps reading.
    fn on_call(&mut self, id: u32, call: super::wire::WireCall) -> Result<(), Violation> {
        self.first_call_at.get_or_insert_with(Instant::now);
        let (call, reply): (HostCall, ReplyRx) = self.relay.host_call(id, call)?;
        // A broker that has returned drops the call, and its reply with it:
        // the child hears `Dropped`, as an isolate thread hears a closed channel.
        let _ = self.call_tx.send(call);
        let replies = self.replies_tx.clone();
        tokio::spawn(
            async move {
                let _ = replies.send((id, reply.await));
            }
            .bind_hub(sentry::Hub::current()),
        );
        Ok(())
    }

    fn on_reply(
        &mut self,
        id: u32,
        result: Option<Result<serde_json::Value, HostError>>,
    ) -> Result<Flow, Violation> {
        let frame = self.relay.reply_frame(id, result);
        if let Err(error) = send(&self.out, &frame) {
            // Too large to cross: the call fails, the run goes on.
            let refusal =
                HostError::backend(format!("the reply does not fit the sandbox wire: {error}"));
            let _ = send(&self.out, &self.relay.reply_frame(id, Some(Err(refusal))));
        }
        Ok(Flow::Continue)
    }

    /// Recorded for the caller as an isolate thread records it. A loopback
    /// child, a thread here, already emitted the line's event; a child process
    /// exports nothing, so its line is emitted here, under the isolate span.
    fn on_log(&self, line: LogLine) {
        if self.child.is_some() {
            self.span
                .in_scope(|| super::super::ops::emit_function_log(&line.level, &line.message));
        }
        if let Ok(mut logs) = self.logs.lock() {
            logs.push(line);
        }
    }

    /// The child's socket closed before it reported: say how it ended.
    async fn ended(mut self) {
        let error = match &self.child {
            Some(child) => {
                let exit = tokio::time::timeout(EXIT_WAIT, child.exited())
                    .await
                    .ok()
                    .flatten();
                if exit.is_none() {
                    child.kill();
                }
                let error = child.ended_without_reporting(exit);
                // Any crash may be an escape attempt: worth a person's look.
                if matches!(error, RuntimeError::SandboxCrashed(_)) {
                    tracing::error!(
                        target: "oxy.custom_app.sandbox",
                        pid = child.pid(),
                        %error,
                        "a function's sandbox child ended without reporting"
                    );
                }
                error
            }
            None => {
                RuntimeError::Internal("the sandbox child ended without reporting a result".into())
            }
        };
        self.finish(Err(error));
    }

    fn violated(mut self, violation: Violation) {
        oxy_telemetry::metrics::record::sandbox_protocol_violation();
        tracing::error!(
            target: "oxy.custom_app.sandbox",
            violation = %violation,
            pid = self.child.as_ref().map(Process::pid),
            "a function's sandbox child broke the protocol; killing it"
        );
        let _ = send(&self.out, &Frame::Terminate);
        if let Some(child) = &self.child {
            child.kill();
        }
        self.finish(Err(RuntimeError::SandboxProtocol(violation.to_string())));
    }

    fn finish(&mut self, result: Result<FnResponse, RuntimeError>) {
        if let Some(done) = self.done_tx.take() {
            let _ = done.send(result);
        }
    }
}

#[cfg(test)]
#[path = "parent_tests.rs"]
mod tests;
