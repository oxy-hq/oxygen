//! The runner's loop: read `Start`, run the engine with its state store,
//! credential provider and event sink answered over frames, and end with
//! `Done`. One run per process, so one call of [`serve`] per process.
//!
//! Three futures share one task, so a panic anywhere drops the runner's end
//! of the stream and the parent reads an end without an outcome, never a hang:
//! - the run, which ends by queueing `Done`;
//! - the writer, the only one that writes, which ends after `Done`;
//! - the reader, which routes replies and `Cancel`, and on the end of the
//!   parent's stream (or a frame it refuses) fails every call in flight and
//!   cancels the run.

use std::convert::Infallible;
use std::sync::Arc;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::calls::{Calls, EventSink, RemoteDsn, RemoteStateStore};
use super::engine::{RunnerEngine, RunnerRun};
use super::redact::Redactor;
use super::wire::{
    Direction, Done, Frame, LogLevel, PROTOCOL_VERSION, Start, WireLog, WireOutcome, read_frame,
    write_frame,
};
use crate::config::AirwayPipelineSpec;
use crate::error::AirwayError;

/// Frames the run may queue ahead of the writer. The engine waits when it is
/// full, as the in-process event channel makes it wait.
const OUTBOX: usize = 64;

/// How a runner's one run ended, for its exit status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Served {
    /// `Done` was written, whatever the outcome in it.
    Done,
    /// The first frame was not a `Start`: nothing ran.
    NoStart,
    /// The run ended but `Done` could not be written: the parent is gone.
    Unreported,
}

/// Serve one run from `reader` to `writer`.
pub(crate) async fn serve<R, W>(mut reader: R, mut writer: W, engine: &dyn RunnerEngine) -> Served
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let start = match read_frame(&mut reader, Direction::ToRunner).await {
        Ok(Some(Frame::Start(start))) => start,
        other => {
            let why = match other {
                Ok(None) => "the parent sent nothing".to_string(),
                Ok(Some(frame)) => format!("the parent's first frame was {:?}", frame.kind()),
                Err(e) => format!("the parent's first frame was refused: {e}"),
            };
            let _ = write_frame(&mut writer, &Frame::Done(Done::failed(why))).await;
            return Served::NoStart;
        }
    };
    let redactor = Arc::new(Redactor::new(&start.secrets));
    let (out, out_rx) = mpsc::channel::<Frame>(OUTBOX);
    let calls = Arc::new(Calls::new(out.clone()));
    let cancel = CancellationToken::new();

    let run = async {
        let result = match prepare(start, &calls, &out, &redactor, &cancel) {
            Ok(run) => engine.run(run).await,
            Err(e) => Err(e),
        };
        let _ = out.send(Frame::Done(done(result, &redactor))).await;
    };
    let read = async {
        read_replies(reader, &calls, &out, &cancel).await;
        std::future::pending::<Infallible>().await
    };
    tokio::select! {
        ((), served) = async { tokio::join!(run, write_frames(writer, out_rx)) } => served,
        never = read => match never {},
    }
}

/// The engine's run from `start`, or why there is none.
fn prepare(
    start: Start,
    calls: &Arc<Calls>,
    out: &mpsc::Sender<Frame>,
    redactor: &Arc<Redactor>,
    cancel: &CancellationToken,
) -> Result<RunnerRun, AirwayError> {
    if start.protocol != PROTOCOL_VERSION {
        return Err(AirwayError::Other(format!(
            "the parent speaks runner protocol {}, this runner {PROTOCOL_VERSION}",
            start.protocol
        )));
    }
    let spec: AirwayPipelineSpec = serde_json::from_value(start.spec)
        .map_err(|e| AirwayError::Other(format!("the run's spec does not parse: {e}")))?;
    // FAIL CLOSED. A QuickBooks grant tolerates exactly one rotation writer,
    // and the token ports (`QuickBooksTokens`) have no call frame yet: a run
    // here would refresh without persisting the new token and void the grant.
    if spec.source.kind == "quickbooks" {
        return Err(AirwayError::Other(
            "a `quickbooks` source cannot run in the airway runner yet: its token \
             custody (`QuickBooksTokens`) has no call to the worker"
                .into(),
        ));
    }
    let credential_provider = start
        .settings
        .dsn_provider
        .then(|| Arc::new(RemoteDsn(calls.clone())) as Arc<dyn crate::CredentialProvider>);
    Ok(RunnerRun {
        spec,
        settings: start.settings,
        state_store: Arc::new(RemoteStateStore(calls.clone())),
        credential_provider,
        events: EventSink {
            out: out.clone(),
            redactor: redactor.clone(),
        },
        cancel: cancel.clone(),
    })
}

/// The `Done` for `result`, its error scrubbed of this run's secrets.
fn done(result: Result<airway::destination::LoadInfo, AirwayError>, redactor: &Redactor) -> Done {
    let outcome = match result.map(|info| serde_json::to_value(&info)) {
        Ok(Ok(load_info)) => WireOutcome::Loaded { load_info },
        Ok(Err(e)) => WireOutcome::Failed {
            error: format!("the load committed but its result does not serialize: {e}"),
        },
        Err(e) => WireOutcome::Failed {
            error: redactor.scrub(&e.to_string()),
        },
    };
    Done { outcome }
}

/// Write every queued frame until `Done` is written. Returns early, dropping
/// the queue so the run's sends fail rather than wait, when the parent stops
/// reading.
async fn write_frames<W: AsyncWrite + Unpin>(
    mut writer: W,
    mut out: mpsc::Receiver<Frame>,
) -> Served {
    while let Some(frame) = out.recv().await {
        let last = matches!(frame, Frame::Done(_));
        let wrote = write_frame(&mut writer, &frame).await;
        match (wrote, last) {
            (Ok(()), true) => return Served::Done,
            (Ok(()), false) => {}
            (Err(_), _) => return Served::Unreported,
        }
    }
    Served::Unreported
}

/// Route the parent's frames until its stream ends; then fail every call and
/// cancel the run. A second `Start` or a refused frame ends it too, said in a
/// `Log`: the parent is trusted, so either is a bug, and the run stops rather
/// than guess.
async fn read_replies<R: AsyncRead + Unpin>(
    mut reader: R,
    calls: &Calls,
    out: &mpsc::Sender<Frame>,
    cancel: &CancellationToken,
) {
    loop {
        let why = match read_frame(&mut reader, Direction::ToRunner).await {
            Ok(Some(Frame::Reply { id, reply })) => {
                calls.answer(id, reply);
                continue;
            }
            Ok(Some(Frame::Cancel)) => {
                cancel.cancel();
                continue;
            }
            Ok(None) => None,
            Ok(Some(frame)) => Some(format!("a second {:?} frame", frame.kind())),
            Err(e) => Some(e.to_string()),
        };
        if let Some(why) = why {
            let log = WireLog {
                level: LogLevel::Error,
                message: format!("the runner refused its parent's input: {why}"),
            };
            let _ = out.try_send(Frame::Log(log));
        }
        break;
    }
    calls.close();
    cancel.cancel();
}
