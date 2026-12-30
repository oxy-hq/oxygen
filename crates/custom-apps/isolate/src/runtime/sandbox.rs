//! Running a function's isolate in a child process behind a socket
//! (`internal-docs/custom-app-function-sandbox.md`: §3 the OS sandbox, §4 the
//! protocol, §6 the stages).
//!
//! ```text
//!   parent (serve or worker)                          child
//!   ────────────────────────                          ─────
//!   broker supervision loop, unchanged                execute_on_engine, unchanged
//!      ▲ HostCall + oneshot                              │ HostCall + oneshot
//!   parent::Session (ParentRelay)        socket       child::Session (ChildRelay)
//!                 frame ⇄ HostCall    ◄──────────►     HostCall ⇄ frame
//! ```
//!
//! - [`wire`]: the frames, the codec, the per-frame caps; [`convert`], the
//!   conversions between the domain types and the wire's.
//! - [`relay`]: the two relays and the caps that span frames.
//! - [`parent`] and [`child`]: the sessions that pump frames through them.
//! - [`process`]: the child process, its descriptors and its reaper;
//!   [`child_main`], its entry (`oxy function-sandbox`); [`os_sandbox`], the
//!   controls it applies to itself; [`pool`], the children kept ready.
//! - [`loopback`] (tests): the child on a thread of this process over
//!   `UnixStream::pair()`, which is how the runtime's tests run through the
//!   wire without a process.

pub(super) mod child;
pub(super) mod child_main;
mod convert;
#[cfg(test)]
pub(super) mod loopback;
mod os_sandbox;
pub(super) mod parent;
mod pool;
pub(super) mod process;
pub(super) mod relay;
pub(super) mod wire;

use sentry::SentryFutureExt;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};

use super::cpu_time::CpuClock;
use super::engine::TerminateHandle;
use super::launch::{Invocation, Started};
use oxy_custom_apps_runtime::function_ctx::RuntimeError;
pub(super) use pool::Sandboxes;
use wire::{Direction, Frame, WireError};

/// Start `invocation` on `child`, a sandbox child that said `Hello`.
pub(super) async fn start_on_child(
    child: pool::Child,
    invocation: Invocation,
) -> Result<Started, RuntimeError> {
    let pool::Child {
        process,
        stream,
        hello,
    } = child;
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
    let (call_tx, call_rx) = mpsc::unbounded_channel();
    let (done_tx, done_rx) = oneshot::channel();
    let pid = process.pid();
    let terminate = parent::start(
        stream,
        parent::Invocation {
            artifact_js,
            ctx_json,
            req,
            heap_limit: oxy_custom_apps_runtime::isolate_heap::heap_limit_bytes(),
            timeout,
            call_tx,
            done_tx,
            logs,
            meters,
            span,
            child: Some(process.clone()),
            hello: Some(hello),
        },
    )
    .map_err(|e| RuntimeError::Internal(format!("sandbox child: {e}")))?;
    Ok(Started {
        call_rx,
        done_rx,
        handle: Some(Box::new(terminate)),
        // Read from now: what the child spent building its isolate is not the
        // run's.
        cpu: cpu_wanted.then(|| CpuClock::of_process(pid)).flatten(),
        child: Some(Box::new(process)),
    })
}

/// Frames read from a peer, and their size on the wire. Bounded, so a peer
/// that floods is held back by the socket rather than buffered here.
type Inbound = mpsc::Receiver<Result<(Frame, usize), WireError>>;

/// How many decoded frames wait for the session before the reader stops
/// reading.
const INBOUND_DEPTH: usize = 64;

/// Read frames travelling `direction` from `reader` until the stream ends or
/// a frame is refused; the refusal is the last thing sent.
fn spawn_reader<R>(reader: R, direction: Direction) -> Inbound
where
    R: AsyncRead + Unpin + Send + 'static,
{
    let (tx, rx) = mpsc::channel(INBOUND_DEPTH);
    tokio::spawn(read_frames(reader, direction, tx).bind_hub(sentry::Hub::current()));
    rx
}

async fn read_frames<R: AsyncRead + Unpin>(
    mut reader: R,
    direction: Direction,
    tx: mpsc::Sender<Result<(Frame, usize), WireError>>,
) {
    loop {
        let next = wire::read_frame(&mut reader, direction).await;
        let last = !matches!(next, Ok(Some(_)));
        let item = match next {
            Ok(Some(frame)) => Ok(frame),
            Ok(None) => return,
            Err(error) => Err(error),
        };
        if tx.send(item).await.is_err() || last {
            return;
        }
    }
}

/// Write each encoded frame to `writer`, whole, in the order sent; shut the
/// stream down once every sender is gone.
fn spawn_writer<W>(writer: W) -> (mpsc::UnboundedSender<Vec<u8>>, tokio::task::JoinHandle<()>)
where
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (tx, rx) = mpsc::unbounded_channel();
    let writing = write_frames(writer, rx).bind_hub(sentry::Hub::current());
    (tx, tokio::spawn(writing))
}

async fn write_frames<W: AsyncWrite + Unpin>(
    mut writer: W,
    mut rx: mpsc::UnboundedReceiver<Vec<u8>>,
) {
    while let Some(bytes) = rx.recv().await {
        if writer.write_all(&bytes).await.is_err() {
            return;
        }
    }
    let _ = writer.shutdown().await;
}

/// Queue `frame` for the writer. A frame the reader would refuse for its size
/// is not sent; the caller hears so.
fn send(out: &mpsc::UnboundedSender<Vec<u8>>, frame: &Frame) -> Result<(), WireError> {
    let bytes = frame.encode()?;
    // The writer is gone only once the peer is: nothing is left to tell.
    let _ = out.send(bytes);
    Ok(())
}

/// The broker's terminate handle for a child: a `Terminate` frame. A child
/// process that does not end on it is killed (`launch::ChildEnd`).
struct FrameTerminate(mpsc::UnboundedSender<Vec<u8>>);

impl TerminateHandle for FrameTerminate {
    fn terminate(&self) {
        let _ = send(&self.0, &Frame::Terminate);
    }
}
