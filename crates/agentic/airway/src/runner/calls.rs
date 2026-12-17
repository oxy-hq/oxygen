//! The runner's side of the three engine inputs that stay with the worker: the
//! state store, the destination's credential provider and the event sink. Each
//! is the engine's own port, implemented over frames: a state-store or
//! credential call is a `Call` the parent answers, an event is an `Event`
//! frame.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use airway::airstack::{AirappEventHandler, PipelineEvent};
use airway::connector::SourceContract;
use airway::state::{PipelineState, StateSnapshot, StateStore};
use async_trait::async_trait;
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use super::redact::Redactor;
use super::wire::{ErrorClass, Frame, WireCall, WireEvent, WireReply};
use crate::events::AirwayEvent;

/// The runner's calls in flight, and the frames it sends.
pub(super) struct Calls {
    out: mpsc::Sender<Frame>,
    pending: Mutex<Pending>,
    next_id: AtomicU32,
}

struct Pending {
    /// False once the parent's side has ended: a call made after that fails
    /// at once rather than waiting on a reply nothing will send.
    open: bool,
    waiting: HashMap<u32, oneshot::Sender<WireReply>>,
}

impl Calls {
    pub(super) fn new(out: mpsc::Sender<Frame>) -> Self {
        Self {
            out,
            pending: Mutex::new(Pending {
                open: true,
                waiting: HashMap::new(),
            }),
            next_id: AtomicU32::new(1),
        }
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A call id: never 0, which marks a frame that carries none.
    fn next_id(&self) -> u32 {
        match self.next_id.fetch_add(1, Ordering::Relaxed) {
            0 => self.next_id.fetch_add(1, Ordering::Relaxed),
            id => id,
        }
    }

    /// Send `call` and wait for its reply. `Err` when the parent is gone or
    /// ended the call unanswered.
    pub(super) async fn call(&self, call: WireCall) -> Result<WireReply, String> {
        let (tx, rx) = oneshot::channel();
        let id = self.next_id();
        {
            let mut pending = self.pending();
            if !pending.open {
                return Err("the airway runner's parent is gone".into());
            }
            pending.waiting.insert(id, tx);
        }
        if self.out.send(Frame::Call { id, call }).await.is_err() {
            self.pending().waiting.remove(&id);
            return Err("the airway runner can no longer send to its parent".into());
        }
        rx.await
            .map_err(|_| "the airway runner's parent ended the call unanswered".to_string())
    }

    /// Hand `reply` to the call waiting on `id`. A reply nothing waits for is
    /// dropped: the parent is trusted, and its call may have been given up.
    pub(super) fn answer(&self, id: u32, reply: WireReply) {
        if let Some(waiting) = self.pending().waiting.remove(&id) {
            let _ = waiting.send(reply);
        }
    }

    /// The parent's side ended: fail every call in flight and every later one.
    pub(super) fn close(&self) {
        let mut pending = self.pending();
        pending.open = false;
        pending.waiting.clear();
    }
}

/// The engine error a failed call raises in a state-store method.
fn state_error(class: ErrorClass, message: String) -> airway::AirwayError {
    match class {
        ErrorClass::Transient => airway::AirwayError::Transient(message),
        ErrorClass::State | ErrorClass::Other => airway::AirwayError::State(message),
    }
}

fn unexpected(call: &str, reply: &WireReply) -> airway::AirwayError {
    let what = match reply {
        WireReply::Snapshot { .. } => "a snapshot",
        WireReply::Ack => "an acknowledgement",
        WireReply::Dsn(_) => "a DSN",
        WireReply::Error(_) => "an error",
    };
    airway::AirwayError::State(format!("the parent answered `{call}` with {what}"))
}

fn json<T: serde::Serialize>(what: &str, value: &T) -> Result<Value, airway::AirwayError> {
    serde_json::to_value(value)
        .map_err(|e| airway::AirwayError::State(format!("serialize {what}: {e}")))
}

fn counts(table_counts: &HashMap<String, usize>) -> BTreeMap<String, u64> {
    table_counts
        .iter()
        .map(|(table, n)| (table.clone(), u64::try_from(*n).unwrap_or(u64::MAX)))
        .collect()
}

/// The engine's state store, answered by the parent's real one.
pub(super) struct RemoteStateStore(pub(super) Arc<Calls>);

impl RemoteStateStore {
    async fn ack(&self, name: &str, call: WireCall) -> Result<(), airway::AirwayError> {
        match self
            .0
            .call(call)
            .await
            .map_err(airway::AirwayError::State)?
        {
            WireReply::Ack => Ok(()),
            WireReply::Error(e) => Err(state_error(e.class, e.message)),
            other => Err(unexpected(name, &other)),
        }
    }
}

#[async_trait]
impl StateStore for RemoteStateStore {
    async fn load(&self) -> Result<StateSnapshot, airway::AirwayError> {
        let reply = self
            .0
            .call(WireCall::StateLoad)
            .await
            .map_err(airway::AirwayError::State)?;
        let (state, schema, version) = match reply {
            WireReply::Snapshot {
                state,
                schema,
                version,
            } => (state, schema, version),
            WireReply::Error(e) => return Err(state_error(e.class, e.message)),
            other => return Err(unexpected("state_load", &other)),
        };
        let parse = |what: &str, e: serde_json::Error| {
            airway::AirwayError::State(format!("deserialize {what}: {e}"))
        };
        Ok(StateSnapshot {
            state: serde_json::from_value::<PipelineState>(state)
                .map_err(|e| parse("PipelineState", e))?,
            schema: schema
                .map(serde_json::from_value)
                .transpose()
                .map_err(|e| parse("Schema", e))?,
            version,
        })
    }

    async fn save(
        &self,
        state: &PipelineState,
        schema: &airway::Schema,
        expected_version: i64,
    ) -> Result<(), airway::AirwayError> {
        let call = WireCall::StateSave {
            state: json("PipelineState", state)?,
            schema: json("Schema", schema)?,
            expected_version,
        };
        self.ack("state_save", call).await
    }

    async fn record_load_start(
        &self,
        load_id: &str,
        pipeline_name: &str,
        schema_hash: &str,
    ) -> Result<(), airway::AirwayError> {
        let call = WireCall::LoadStarted {
            load_id: load_id.to_string(),
            pipeline_name: pipeline_name.to_string(),
            schema_hash: schema_hash.to_string(),
        };
        self.ack("load_started", call).await
    }

    async fn record_load_complete(
        &self,
        load_id: &str,
        table_counts: &HashMap<String, usize>,
    ) -> Result<(), airway::AirwayError> {
        let call = WireCall::LoadCompleted {
            load_id: load_id.to_string(),
            table_counts: counts(table_counts),
        };
        self.ack("load_completed", call).await
    }

    async fn record_load_partial(
        &self,
        load_id: &str,
        table_counts: &HashMap<String, usize>,
    ) -> Result<(), airway::AirwayError> {
        let call = WireCall::LoadPartial {
            load_id: load_id.to_string(),
            table_counts: counts(table_counts),
        };
        self.ack("load_partial", call).await
    }

    async fn record_load_failed(
        &self,
        load_id: &str,
        error: &str,
    ) -> Result<(), airway::AirwayError> {
        let call = WireCall::LoadFailed {
            load_id: load_id.to_string(),
            error: error.to_string(),
        };
        self.ack("load_failed", call).await
    }
}

/// The destination's credential provider: a fresh DSN from the parent on
/// every (re)connect, so the runner never holds one longer than a connection.
pub(super) struct RemoteDsn(pub(super) Arc<Calls>);

#[async_trait]
impl crate::CredentialProvider for RemoteDsn {
    async fn connection_string(&self) -> Result<String, String> {
        match self.0.call(WireCall::DestinationDsn).await? {
            WireReply::Dsn(dsn) => Ok(dsn.0),
            WireReply::Error(e) => Err(e.message),
            other => Err(unexpected("destination_dsn", &other).to_string()),
        }
    }
}

/// Where the runner's events go: `Event` frames to the parent.
#[derive(Clone)]
pub(crate) struct EventSink {
    pub(super) out: mpsc::Sender<Frame>,
    pub(super) redactor: Arc<Redactor>,
}

impl EventSink {
    /// The engine's event handler, with the source's declared contracts, as
    /// the in-process `EventForwarder` takes them.
    pub(crate) fn handler(
        self,
        declared_contracts: HashMap<String, SourceContract>,
    ) -> FrameForwarder {
        FrameForwarder {
            sink: self,
            declared_contracts,
        }
    }
}

/// Subscriber on airway's `EventBus` that sends every event to the parent,
/// translated through [`AirwayEvent`] as in process. The parent stamps `ts`.
pub(crate) struct FrameForwarder {
    sink: EventSink,
    declared_contracts: HashMap<String, SourceContract>,
}

#[async_trait]
impl AirappEventHandler for FrameForwarder {
    async fn handle_event(&self, event: PipelineEvent) -> Result<(), airway::AirwayError> {
        let domain = AirwayEvent::from_engine(event, Some(&self.declared_contracts));
        // An event that cannot serialize, or a parent that stopped reading,
        // must not fail the load, as in process.
        if let Ok(mut event) = serde_json::to_value(&domain) {
            self.sink.redactor.scrub_json(&mut event);
            let _ = self.sink.out.send(Frame::Event(WireEvent { event })).await;
        }
        Ok(())
    }
}
