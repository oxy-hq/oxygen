//! The parent's side of an `oxy airway-runner` run: hand over `Start`, answer
//! the runner's calls from the worker's real state store and credential
//! provider, put its events on the run's event channel, and return its
//! outcome. Transport-agnostic: any byte stream pair, the claimed pod's exec
//! stream in step 4, an in-memory pipe in the loopback tests.
//!
//! **Every frame from the runner is hostile.** The codec refuses an oversized,
//! unknown or misdirected frame (`super::wire`); here a state save or an event
//! that does not parse into its type fails the run; and any of those, a
//! truncated frame or an end of the stream without `Done` is a failed outcome,
//! never a hang and never a success.

use std::convert::Infallible;
use std::sync::Arc;

use airway::state::{PipelineState, StateStore};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::wire::{
    Direction, Dsn, ErrorClass, Frame, LogLevel, Start, WireCall, WireCallError, WireEvent,
    WireLog, WireOutcome, WireReply, read_frame, write_frame,
};
use crate::events::AirwayEvent;

/// Frames the parent may queue ahead of its writer: replies and the one
/// `Cancel`.
const OUTBOX: usize = 8;

/// The worker's side of the engine's inputs, which the runner reaches through
/// `Call` and `Event` frames.
pub struct ParentPorts {
    /// The run's real state store (`AirwayPgStateStore`, or the run-scoped one
    /// for a resumable backfill).
    pub state_store: Arc<dyn StateStore>,
    /// The destination's credential provider, for an `airhouse_managed`
    /// destination. Sets `RunSettings::dsn_provider` in the `Start` sent.
    pub credential_provider: Option<Arc<dyn crate::CredentialProvider>>,
    /// The run's event channel, as `AirwayWorker::execute` hands the runtime.
    pub events: mpsc::Sender<(String, Value)>,
    /// The task's cancel: sends the runner `Cancel`.
    pub cancel: CancellationToken,
}

/// How a runner's run ended.
#[derive(Debug)]
pub struct RunnerOutcome {
    /// The load, or the error the run failed with.
    pub result: Result<airway::destination::LoadInfo, String>,
    /// Whether a `pipeline_error` reached the event channel, so the caller
    /// knows not to emit a fallback one (`worker::fallback_pipeline_error`).
    pub reported_error: bool,
}

impl RunnerOutcome {
    pub(crate) fn failed(error: impl Into<String>, reported_error: bool) -> Self {
        Self {
            result: Err(error.into()),
            reported_error,
        }
    }
}

/// Run `start` on the runner at the other end of `reader` and `writer`, and
/// return its outcome.
pub async fn serve<R, W>(
    reader: R,
    writer: W,
    mut start: Start,
    ports: ParentPorts,
) -> RunnerOutcome
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    start.settings.dsn_provider = ports.credential_provider.is_some();
    let (out, out_rx) = mpsc::channel::<Frame>(OUTBOX);
    if out.send(Frame::Start(start)).await.is_err() {
        return RunnerOutcome::failed("the airway runner's outbox closed", false);
    }
    let write = async {
        write_frames(writer, out_rx).await;
        std::future::pending::<Infallible>().await
    };
    let cancel = async {
        ports.cancel.cancelled().await;
        let _ = out.send(Frame::Cancel).await;
        std::future::pending::<Infallible>().await
    };
    tokio::select! {
        outcome = read_frames(reader, &ports, &out) => outcome,
        never = write => match never {},
        never = cancel => match never {},
    }
}

/// Write queued frames until the runner stops reading.
async fn write_frames<W: AsyncWrite + Unpin>(mut writer: W, mut out: mpsc::Receiver<Frame>) {
    while let Some(frame) = out.recv().await {
        if write_frame(&mut writer, &frame).await.is_err() {
            return;
        }
    }
}

/// Read the runner's frames until `Done`, its stream's end, or a frame this
/// side refuses.
async fn read_frames<R: AsyncRead + Unpin>(
    mut reader: R,
    ports: &ParentPorts,
    out: &mpsc::Sender<Frame>,
) -> RunnerOutcome {
    let mut reported_error = false;
    loop {
        let frame = match read_frame(&mut reader, Direction::ToParent).await {
            Ok(Some(frame)) => frame,
            Ok(None) => {
                return RunnerOutcome::failed(
                    "the airway runner ended without an outcome",
                    reported_error,
                );
            }
            Err(e) => {
                return RunnerOutcome::failed(
                    format!("the airway runner sent a frame that was refused: {e}"),
                    reported_error,
                );
            }
        };
        match frame {
            Frame::Call { id, call } => {
                let reply = answer(ports, call).await;
                // A runner that stopped reading also ends its stream, which
                // the next read reports.
                let _ = out.send(Frame::Reply { id, reply }).await;
            }
            Frame::Event(event) => match accept_event(event) {
                Ok((event_type, value)) => {
                    reported_error |= event_type == "pipeline_error";
                    let _ = ports.events.send((event_type, value)).await;
                }
                Err(why) => return RunnerOutcome::failed(why, reported_error),
            },
            Frame::Log(log) => log_line(&log),
            Frame::Done(done) => return outcome(done.outcome, reported_error),
            other => {
                return RunnerOutcome::failed(
                    format!("the airway runner sent a {:?} frame", other.kind()),
                    reported_error,
                );
            }
        }
    }
}

/// An event from the runner, parsed into [`AirwayEvent`] so the stream never
/// carries one it does not know, re-serialized and stamped with `ts` as the
/// in-process forwarder stamps it.
fn accept_event(event: WireEvent) -> Result<(String, Value), String> {
    let refused =
        |e: serde_json::Error| format!("the airway runner sent an event that was refused: {e}");
    let domain: AirwayEvent = serde_json::from_value(event.event).map_err(refused)?;
    let mut value = serde_json::to_value(&domain).map_err(refused)?;
    crate::worker::stamp_emit_time(&mut value);
    let event_type = value
        .get("event_type")
        .and_then(Value::as_str)
        .unwrap_or("airway_event")
        .to_string();
    Ok((event_type, value))
}

fn log_line(log: &WireLog) {
    let message = &log.message;
    match log.level {
        LogLevel::Info => tracing::info!(target: "airway_runner", %message),
        LogLevel::Warn => tracing::warn!(target: "airway_runner", %message),
        LogLevel::Error => tracing::error!(target: "airway_runner", %message),
    }
}

fn outcome(outcome: WireOutcome, reported_error: bool) -> RunnerOutcome {
    let result = match outcome {
        WireOutcome::Loaded { load_info } => serde_json::from_value(load_info)
            .map_err(|e| format!("the airway runner's load result was refused: {e}")),
        WireOutcome::Failed { error } => Err(error),
    };
    RunnerOutcome {
        result,
        reported_error,
    }
}

fn call_error(class: ErrorClass, message: impl Into<String>) -> WireReply {
    WireReply::Error(WireCallError {
        class,
        message: message.into(),
    })
}

/// The engine error a state store raised, classed so the runner raises the
/// same variant.
fn engine_error(e: &airway::AirwayError) -> WireReply {
    let class = match e {
        airway::AirwayError::State(_) => ErrorClass::State,
        airway::AirwayError::Transient(_) => ErrorClass::Transient,
        _ => ErrorClass::Other,
    };
    let message = match e {
        airway::AirwayError::State(m) | airway::AirwayError::Transient(m) => m.clone(),
        other => other.to_string(),
    };
    call_error(class, message)
}

fn ack(result: Result<(), airway::AirwayError>) -> WireReply {
    match result {
        Ok(()) => WireReply::Ack,
        Err(e) => engine_error(&e),
    }
}

/// Answer one call from the worker's real ports.
async fn answer(ports: &ParentPorts, call: WireCall) -> WireReply {
    match call {
        WireCall::StateLoad => load(ports.state_store.as_ref()).await,
        WireCall::StateSave {
            state,
            schema,
            expected_version,
        } => save(ports.state_store.as_ref(), state, schema, expected_version).await,
        WireCall::DestinationDsn => dsn(ports.credential_provider.as_deref()).await,
        audit => record(ports.state_store.as_ref(), audit).await,
    }
}

async fn load(store: &dyn StateStore) -> WireReply {
    let snapshot = match store.load().await {
        Ok(snapshot) => snapshot,
        Err(e) => return engine_error(&e),
    };
    let state = serde_json::to_value(&snapshot.state);
    let schema = snapshot
        .schema
        .as_ref()
        .map(serde_json::to_value)
        .transpose();
    match (state, schema) {
        (Ok(state), Ok(schema)) => WireReply::Snapshot {
            state,
            schema,
            version: snapshot.version,
        },
        (Err(e), _) | (_, Err(e)) => call_error(ErrorClass::State, format!("serialize state: {e}")),
    }
}

async fn save(
    store: &dyn StateStore,
    state: Value,
    schema: Value,
    expected_version: i64,
) -> WireReply {
    let state = serde_json::from_value::<PipelineState>(state);
    let schema = serde_json::from_value::<airway::Schema>(schema);
    match (state, schema) {
        (Ok(state), Ok(schema)) => ack(store.save(&state, &schema, expected_version).await),
        (Err(e), _) | (_, Err(e)) => call_error(
            ErrorClass::Other,
            format!("the runner's state save was refused: {e}"),
        ),
    }
}

async fn record(store: &dyn StateStore, call: WireCall) -> WireReply {
    let counts = |counts: std::collections::BTreeMap<String, u64>| {
        counts
            .into_iter()
            .map(|(table, n)| (table, usize::try_from(n).unwrap_or(usize::MAX)))
            .collect::<std::collections::HashMap<_, _>>()
    };
    let result = match call {
        WireCall::LoadStarted {
            load_id,
            pipeline_name,
            schema_hash,
        } => {
            store
                .record_load_start(&load_id, &pipeline_name, &schema_hash)
                .await
        }
        WireCall::LoadCompleted {
            load_id,
            table_counts,
        } => {
            store
                .record_load_complete(&load_id, &counts(table_counts))
                .await
        }
        WireCall::LoadPartial {
            load_id,
            table_counts,
        } => {
            store
                .record_load_partial(&load_id, &counts(table_counts))
                .await
        }
        WireCall::LoadFailed { load_id, error } => store.record_load_failed(&load_id, &error).await,
        WireCall::StateLoad | WireCall::StateSave { .. } | WireCall::DestinationDsn => {
            return call_error(ErrorClass::Other, "not a load-audit call");
        }
    };
    ack(result)
}

async fn dsn(provider: Option<&dyn crate::CredentialProvider>) -> WireReply {
    let Some(provider) = provider else {
        return call_error(
            ErrorClass::Other,
            "this run has no destination credential provider",
        );
    };
    match provider.connection_string().await {
        Ok(dsn) => WireReply::Dsn(Dsn(dsn)),
        Err(e) => call_error(ErrorClass::Other, e),
    }
}
