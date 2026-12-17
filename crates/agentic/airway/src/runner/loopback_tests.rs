//! The runner and its parent over an in-memory pipe (`super::loopback`):
//! every frame crosses a real byte stream. The engine is scripted, so a test
//! drives exactly the calls it names; the real engine's own refusal is the
//! last test.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};

use airway::airstack::{AirappEventHandler, PipelineEvent};
use airway::destination::LoadInfo;
use airway::state::{PipelineState, ResourceState, StateSnapshot, StateStore};
use async_trait::async_trait;
use chrono::Utc;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::engine::{AirwayEngine, RunnerEngine, RunnerRun};
use super::loopback;
use super::parent::{ParentPorts, RunnerOutcome};
use super::wire::{
    Direction, Done, Frame, HEADER_LEN, MAX_FRAME_FROM_RUNNER, PROTOCOL_VERSION, RunSettings,
    Secrets, Start, read_frame, write_frame,
};
use crate::error::AirwayError;

// ── Fixtures ────────────────────────────────────────────────────────────────

/// An engine that runs the closure it holds.
struct Script<F>(F);

/// A scripted engine. The bounds name the closure's output, so its async block
/// needs no annotation.
fn script<F, Fut>(f: F) -> Arc<dyn RunnerEngine>
where
    F: Fn(RunnerRun) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<LoadInfo, AirwayError>> + Send + 'static,
{
    Arc::new(Script(f))
}

#[async_trait]
impl<F, Fut> RunnerEngine for Script<F>
where
    F: Fn(RunnerRun) -> Fut + Send + Sync,
    Fut: Future<Output = Result<LoadInfo, AirwayError>> + Send,
{
    async fn run(&self, run: RunnerRun) -> Result<LoadInfo, AirwayError> {
        (self.0)(run).await
    }
}

/// The parent's state store: one row, version-checked as the real one is.
#[derive(Default)]
struct MemoryStore {
    row: Mutex<Option<(PipelineState, airway::Schema, i64)>>,
    audit: Mutex<Vec<String>>,
}

#[async_trait]
impl StateStore for MemoryStore {
    async fn load(&self) -> Result<StateSnapshot, airway::AirwayError> {
        Ok(match self.row.lock().unwrap().clone() {
            None => StateSnapshot::default(),
            Some((state, schema, version)) => StateSnapshot {
                state,
                schema: Some(schema),
                version,
            },
        })
    }

    async fn save(
        &self,
        state: &PipelineState,
        schema: &airway::Schema,
        expected_version: i64,
    ) -> Result<(), airway::AirwayError> {
        let mut row = self.row.lock().unwrap();
        let current = row.as_ref().map_or(0, |(_, _, version)| *version);
        if current != expected_version {
            return Err(airway::AirwayError::State(format!(
                "version is {current}, not {expected_version}"
            )));
        }
        *row = Some((state.clone(), schema.clone(), expected_version + 1));
        Ok(())
    }

    async fn record_load_start(
        &self,
        load_id: &str,
        pipeline_name: &str,
        _schema_hash: &str,
    ) -> Result<(), airway::AirwayError> {
        self.audit
            .lock()
            .unwrap()
            .push(format!("start {load_id} {pipeline_name}"));
        Ok(())
    }

    async fn record_load_complete(
        &self,
        load_id: &str,
        table_counts: &HashMap<String, usize>,
    ) -> Result<(), airway::AirwayError> {
        let rows: usize = table_counts.values().sum();
        self.audit
            .lock()
            .unwrap()
            .push(format!("complete {load_id} {rows}"));
        Ok(())
    }
}

/// A credential provider that mints a new DSN on every call.
#[derive(Default)]
struct Minting(Mutex<u32>);

#[async_trait]
impl crate::CredentialProvider for Minting {
    async fn connection_string(&self) -> Result<String, String> {
        let mut n = self.0.lock().unwrap();
        *n += 1;
        Ok(format!(
            "postgres://role:minted-{n}@airhouse.example.com/ws"
        ))
    }
}

struct Parent {
    ports: ParentPorts,
    events: mpsc::Receiver<(String, Value)>,
    cancel: CancellationToken,
}

fn parent(
    store: Arc<MemoryStore>,
    credential_provider: Option<Arc<dyn crate::CredentialProvider>>,
) -> Parent {
    let (tx, events) = mpsc::channel(64);
    let cancel = CancellationToken::new();
    Parent {
        ports: ParentPorts {
            state_store: store,
            credential_provider,
            events: tx,
            cancel: cancel.clone(),
        },
        events,
        cancel,
    }
}

fn spec(kind: &str, config: Value) -> Value {
    json!({
        "name": "orders_sync",
        "source": {"kind": kind, "config": config},
        "destination": {"kind": "memory", "config": {}},
    })
}

fn start() -> Start {
    start_with(spec(
        "rest_api",
        json!({"base_url": "https://api.example.com", "endpoints": []}),
    ))
}

fn start_with(spec: Value) -> Start {
    Start {
        protocol: PROTOCOL_VERSION,
        spec,
        secrets: Secrets::default(),
        settings: RunSettings::default(),
    }
}

fn load_info(load_id: &str) -> LoadInfo {
    LoadInfo {
        load_id: load_id.to_string(),
        tables_loaded: vec!["orders".into()],
        rows_loaded: HashMap::from([("orders".to_string(), 3)]),
        started_at: Utc::now(),
        finished_at: Utc::now(),
        folds: Vec::new(),
    }
}

fn drain(mut events: mpsc::Receiver<(String, Value)>) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    while let Ok(event) = events.try_recv() {
        out.push(event);
    }
    out
}

fn failure(outcome: &RunnerOutcome) -> String {
    match &outcome.result {
        Ok(info) => panic!("expected a failed outcome, got load {}", info.load_id),
        Err(e) => e.clone(),
    }
}

// ── The run, end to end over frames ────────────────────────────────────────

/// Load the cursor, advance it, save it under the version read, and record
/// the load: every state-store call crosses the wire and lands in the
/// parent's store.
#[tokio::test]
async fn a_run_writes_its_cursor_through_the_parent() {
    let store = Arc::new(MemoryStore::default());
    let Parent { ports, events, .. } = parent(store.clone(), None);
    let engine = script(|run: RunnerRun| async move {
        let snapshot = run.state_store.load().await?;
        assert_eq!(snapshot.version, 0, "a first run reads no row");
        let mut state = snapshot.state;
        let mut resource = ResourceState::default();
        resource
            .custom
            .insert("cursor".into(), json!("2026-12-01T00:00:00Z"));
        state.resource_states.insert("orders".into(), resource);
        state.pipeline_name = run.spec.name.clone();
        run.state_store
            .record_load_start("l1", &run.spec.name, "hash")
            .await?;
        run.state_store
            .save(
                &state,
                &airway::Schema::new("orders_sync"),
                snapshot.version,
            )
            .await?;
        run.state_store
            .record_load_complete("l1", &HashMap::from([("orders".to_string(), 3)]))
            .await?;
        Ok(load_info("l1"))
    });

    let outcome = loopback::run(start(), ports, engine).await;

    let info = outcome.result.expect("the run loads");
    assert_eq!(info.load_id, "l1");
    assert_eq!(info.rows_loaded["orders"], 3);
    assert!(!outcome.reported_error);
    let (state, schema, version) = store.row.lock().unwrap().clone().expect("a saved row");
    assert_eq!(version, 1, "saved once, under the version read");
    assert_eq!(state.pipeline_name, "orders_sync");
    assert_eq!(
        state.resource_states["orders"].custom["cursor"],
        json!("2026-12-01T00:00:00Z")
    );
    assert_eq!(schema.name, "orders_sync");
    assert_eq!(
        *store.audit.lock().unwrap(),
        vec!["start l1 orders_sync", "complete l1 3"]
    );
    assert!(drain(events).is_empty());
}

/// The parent's store refuses a stale version with `State`, and the engine
/// sees `State`: the conflict it reloads on keeps its kind across the wire.
#[tokio::test]
async fn a_version_conflict_reaches_the_engine_as_a_state_error() {
    let store = Arc::new(MemoryStore::default());
    let Parent { ports, .. } = parent(store.clone(), None);
    let engine = script(|run: RunnerRun| async move {
        let err = run
            .state_store
            .save(&PipelineState::default(), &airway::Schema::new("p"), 7)
            .await
            .expect_err("version 7 is stale");
        match err {
            airway::AirwayError::State(message) => Err(AirwayError::Other(message)),
            other => panic!("expected a state error, got {other}"),
        }
    });

    let outcome = loopback::run(start(), ports, engine).await;

    assert_eq!(failure(&outcome), "airway: version is 0, not 7");
    assert!(store.row.lock().unwrap().is_none(), "nothing saved");
}

/// Each (re)connect asks the parent, which mints a fresh credential: the
/// runner never holds a DSN longer than one connection.
#[tokio::test]
async fn the_destination_dsn_is_minted_again_on_every_call() {
    let minting = Arc::new(Minting::default());
    let Parent { ports, .. } = parent(
        Arc::default(),
        Some(minting.clone() as Arc<dyn crate::CredentialProvider>),
    );
    let engine = script(|run: RunnerRun| async move {
        let provider = run
            .credential_provider
            .expect("the parent has a provider, so the runner has one");
        let first = provider
            .connection_string()
            .await
            .map_err(AirwayError::Other)?;
        let second = provider
            .connection_string()
            .await
            .map_err(AirwayError::Other)?;
        assert_ne!(first, second, "a reconnect gets a fresh credential");
        Ok(load_info(&format!("{first} | {second}")))
    });

    let outcome = loopback::run(start(), ports, engine).await;

    assert_eq!(
        outcome.result.expect("the run loads").load_id,
        "postgres://role:minted-1@airhouse.example.com/ws | \
         postgres://role:minted-2@airhouse.example.com/ws"
    );
    assert_eq!(*minting.0.lock().unwrap(), 2);
}

/// A parent with no provider gives the runner none, so a destination with a
/// static DSN uses it, as in process.
#[tokio::test]
async fn no_provider_at_the_parent_means_none_in_the_runner() {
    let Parent { ports, .. } = parent(Arc::default(), None);
    let engine = script(|run: RunnerRun| async move {
        assert!(run.credential_provider.is_none());
        assert!(!run.settings.dsn_provider);
        Ok(load_info("l"))
    });
    let outcome = loopback::run(start(), ports, engine).await;
    outcome.result.expect("the run loads");
}

/// Every event reaches the parent's channel in order, parsed, stamped with
/// `ts`, and scrubbed of this run's secrets; a `pipeline_error` is reported
/// so the caller emits no fallback.
#[tokio::test]
async fn events_stream_to_the_parent_in_order() {
    let Parent { ports, events, .. } = parent(Arc::default(), None);
    let engine = script(|run: RunnerRun| async move {
        let handler = run.events.handler(HashMap::new());
        for event in [
            PipelineEvent::LoadStarted {
                pipeline_name: "orders_sync".into(),
                load_id: "l1".into(),
            },
            PipelineEvent::PipelineError {
                pipeline_name: "orders_sync".into(),
                load_id: Some("l1".into()),
                error: "401 from https://api.example.com/?key=k-123456".into(),
            },
        ] {
            handler.handle_event(event).await?;
        }
        Err(AirwayError::Other("401 with key k-123456".into()))
    });
    let mut start = start();
    start.secrets = Secrets([("api_key".to_string(), "k-123456".to_string())].into());

    let outcome = loopback::run(start, ports, engine).await;

    assert_eq!(failure(&outcome), "airway: 401 with key [secret api_key]");
    assert!(
        outcome.reported_error,
        "the engine's pipeline_error was seen"
    );
    let events = drain(events);
    let types: Vec<&str> = events.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(types, ["load_started", "pipeline_error"]);
    for (_, value) in &events {
        assert!(value["ts"].is_string(), "stamped on arrival: {value}");
    }
    assert_eq!(
        events[1].1["error"],
        json!("401 from https://api.example.com/?key=[secret api_key]")
    );
}

/// The task's cancel reaches the engine's token through a `Cancel` frame.
#[tokio::test]
async fn a_cancel_reaches_the_engine() {
    let Parent {
        ports,
        mut events,
        cancel,
    } = parent(Arc::default(), None);
    let engine = script(|run: RunnerRun| async move {
        let handler = run.events.handler(HashMap::new());
        handler
            .handle_event(PipelineEvent::LoadStarted {
                pipeline_name: "orders_sync".into(),
                load_id: "l1".into(),
            })
            .await?;
        run.cancel.cancelled().await;
        Err(AirwayError::Other("cancelled".into()))
    });

    let (outcome, ()) = tokio::join!(loopback::run(start(), ports, engine), async {
        events.recv().await.expect("the run started");
        cancel.cancel();
    });

    assert_eq!(failure(&outcome), "airway: cancelled");
}

// ── Refusals: each a failed outcome, never a hang ─────────────────────────

fn crash() -> Result<LoadInfo, AirwayError> {
    panic!("the engine crashed")
}

#[tokio::test]
async fn a_runner_that_crashes_fails_the_run() {
    let Parent { ports, .. } = parent(Arc::default(), None);
    let engine = script(|_run: RunnerRun| async move { crash() });
    let outcome = loopback::run(start(), ports, engine).await;
    assert_eq!(
        failure(&outcome),
        "the airway runner ended without an outcome"
    );
}

/// Read the `Start`, then run `then` on the runner's write half.
async fn after_start<F, Fut>(then: F) -> RunnerOutcome
where
    F: FnOnce(tokio::io::WriteHalf<tokio::io::DuplexStream>) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let Parent { ports, .. } = parent(Arc::default(), None);
    loopback::run_scripted(start(), ports, |mut read, write| async move {
        let first = read_frame(&mut read, Direction::ToRunner).await;
        assert!(matches!(first, Ok(Some(Frame::Start(_)))), "{first:?}");
        then(write).await;
    })
    .await
}

#[tokio::test]
async fn a_truncated_frame_fails_the_run() {
    let outcome = after_start(|mut write| async move {
        let bytes = Frame::Done(Done::failed("never whole"))
            .encode()
            .expect("encodes");
        write.write_all(&bytes[..bytes.len() - 3]).await.unwrap();
    })
    .await;
    assert_eq!(
        failure(&outcome),
        "the airway runner sent a frame that was refused: frame truncated"
    );
}

/// The length is refused from the header alone, before a byte of the payload
/// is read or allocated.
#[tokio::test]
async fn an_oversized_frame_is_refused() {
    let outcome = after_start(|mut write| async move {
        let mut head = (MAX_FRAME_FROM_RUNNER + 1).to_be_bytes().to_vec();
        head.push(0x12);
        head.extend_from_slice(&0u32.to_be_bytes());
        assert_eq!(head.len(), HEADER_LEN);
        write.write_all(&head).await.unwrap();
    })
    .await;
    assert_eq!(
        failure(&outcome),
        format!(
            "the airway runner sent a frame that was refused: frame of {} bytes, over {}",
            MAX_FRAME_FROM_RUNNER + 1,
            MAX_FRAME_FROM_RUNNER
        )
    );
}

#[tokio::test]
async fn an_unknown_kind_is_refused() {
    let outcome = after_start(|mut write| async move {
        let mut frame = 5u32.to_be_bytes().to_vec();
        frame.push(0x7f);
        frame.extend_from_slice(&0u32.to_be_bytes());
        write.write_all(&frame).await.unwrap();
    })
    .await;
    assert_eq!(
        failure(&outcome),
        "the airway runner sent a frame that was refused: unknown frame kind 0x7f"
    );
}

/// An event the stream does not know is refused, not passed through.
#[tokio::test]
async fn an_unknown_event_is_refused() {
    let outcome = after_start(|mut write| async move {
        let event = Frame::Event(super::wire::WireEvent {
            event: json!({"event_type": "rm_rf", "path": "/"}),
        });
        write_frame(&mut write, &event).await.unwrap();
    })
    .await;
    let error = failure(&outcome);
    assert!(
        error.starts_with("the airway runner sent an event that was refused:"),
        "{error}"
    );
}

/// The runner refuses a first frame that is not a `Start` the same way, and
/// says so in `Done`.
#[tokio::test]
async fn the_runner_refuses_an_unknown_kind_from_its_parent() {
    let (mut parent_end, runner_end) = tokio::io::duplex(1024);
    let (read, write) = tokio::io::split(runner_end);
    let engine = script(|_run: RunnerRun| async move { crash() });
    let mut frame = 5u32.to_be_bytes().to_vec();
    frame.push(0x0f);
    frame.extend_from_slice(&0u32.to_be_bytes());
    parent_end.write_all(&frame).await.unwrap();

    let served = super::child::serve(read, write, engine.as_ref()).await;

    assert_eq!(served, super::child::Served::NoStart);
    let done = read_frame(&mut parent_end, Direction::ToParent).await;
    assert_eq!(
        done,
        Ok(Some(Frame::Done(Done::failed(
            "the parent's first frame was refused: unknown frame kind 0x0f"
        ))))
    );
    let mut rest = Vec::new();
    parent_end.read_to_end(&mut rest).await.unwrap();
    assert!(rest.is_empty(), "nothing after Done");
}

#[tokio::test]
async fn a_protocol_mismatch_fails_the_run() {
    let Parent { ports, .. } = parent(Arc::default(), None);
    let mut start = start();
    start.protocol = PROTOCOL_VERSION + 1;
    let engine = script(|_run: RunnerRun| async move { crash() });
    let outcome = loopback::run(start, ports, engine).await;
    assert_eq!(
        failure(&outcome),
        format!(
            "airway: the parent speaks runner protocol {}, this runner {PROTOCOL_VERSION}",
            PROTOCOL_VERSION + 1
        )
    );
}

/// QuickBooks token custody has no call yet, so the runner refuses the source
/// rather than refresh a grant it cannot persist.
#[tokio::test]
async fn a_quickbooks_source_is_refused() {
    let Parent { ports, .. } = parent(Arc::default(), None);
    let engine = script(|_run: RunnerRun| async move { crash() });
    let start = start_with(spec("quickbooks", json!({})));
    let outcome = loopback::run(start, ports, engine).await;
    let error = failure(&outcome);
    assert!(error.contains("`quickbooks` source cannot run"), "{error}");
}

/// The real engine keeps the public-only egress check: a source naming the
/// cloud metadata address is refused before anything is built or dialled.
#[tokio::test]
async fn the_real_engine_refuses_a_private_host() {
    let Parent { ports, .. } = parent(Arc::default(), None);
    let start = start_with(spec(
        "rest_api",
        json!({"base_url": "http://169.254.169.254/latest/", "endpoints": []}),
    ));
    let outcome = loopback::run(start, ports, Arc::new(AirwayEngine::without_install())).await;
    let error = failure(&outcome);
    assert!(error.contains("outside the public internet"), "{error}");
}
