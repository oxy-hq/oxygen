//! The frames between an Airway run's parent (the worker that claimed the run)
//! and `oxy airway-runner`, and the codec for them
//! (`internal-docs/2026-12-16-agent-sandbox-workloads-design.md`, "1. Airway:
//! one sandbox per run").
//!
//! A frame is `u32 length | u8 kind | u32 call id | payload`, big-endian, where
//! `length` counts everything after itself. Payloads are JSON. Only `Call` and
//! `Reply` carry a call id; every other frame carries 0.
//!
//! **A mirror, not a share.** The header and the reader are the function
//! sandbox's (`oxy_custom_apps_isolate`'s `runtime::sandbox::wire`), kept in
//! step by hand. Sharing them would need a crate both can name: this crate is
//! T1 and the isolate T2, so it would have to be the kernel, and a stream
//! reader is I/O the kernel may not hold (`crate-layers.toml` `[kernel]`:
//! tokio's `sync` and `rt` only). The two protocols share the header and
//! nothing else: their kinds, payloads and caps differ.
//!
//! **The wire has its own types.** The engine's state, schema and load result
//! and the kernel's pipeline spec travel as JSON values that each end parses
//! strictly at its edge (`super::calls`, `super::parent`), so a change to one
//! of those types cannot change the framing.
//!
//! **The parent reads every frame as hostile.** The runner runs connectors
//! over tenant configuration against the network. The decoder refuses, before
//! it allocates, a length over the reading side's cap; it refuses an unknown
//! kind, a kind that travels the other way, a call id on a frame that takes
//! none, and a payload that does not parse into exactly its struct
//! (`deny_unknown_fields`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::deployment_config::DeploymentValues;

/// Sent in `Start`. A runner speaking another version fails the run: parent
/// and runner ship in one binary, so a mismatch is a bug, not a negotiation.
pub const PROTOCOL_VERSION: u32 = 1;

/// `length`, `kind` and `call id`.
pub const HEADER_LEN: usize = 9;
/// What `length` counts beyond the payload: the kind and the call id.
const LENGTH_OVERHEAD: u32 = 5;

/// The largest frame a runner may send: an event, or a state save carrying
/// the cursor and the whole stored schema of a wide source.
pub const MAX_FRAME_FROM_RUNNER: u32 = 64 * 1024 * 1024;
/// The largest frame a parent may send: `Start` (the spec and this run's
/// secrets) or a state snapshot.
pub const MAX_FRAME_FROM_PARENT: u32 = 64 * 1024 * 1024;

/// Which way a frame travels, and so which kinds a reader accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Parent to runner: `Start`, `Reply`, `Cancel`.
    ToRunner,
    /// Runner to parent: `Call`, `Event`, `Log`, `Done`.
    ToParent,
}

impl Direction {
    /// The largest `length` a reader on this direction accepts.
    pub const fn max_frame(self) -> u32 {
        match self {
            Direction::ToRunner => MAX_FRAME_FROM_PARENT,
            Direction::ToParent => MAX_FRAME_FROM_RUNNER,
        }
    }
}

/// A frame's kind byte. Parent-to-runner kinds are below `0x10`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Start = 0x01,
    Reply = 0x02,
    Cancel = 0x03,
    Call = 0x11,
    Event = 0x12,
    Log = 0x13,
    Done = 0x14,
}

impl Kind {
    pub const ALL: [Kind; 7] = [
        Kind::Start,
        Kind::Reply,
        Kind::Cancel,
        Kind::Call,
        Kind::Event,
        Kind::Log,
        Kind::Done,
    ];

    fn of(byte: u8) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| *kind as u8 == byte)
    }

    pub const fn direction(self) -> Direction {
        match (self as u8) < 0x10 {
            true => Direction::ToRunner,
            false => Direction::ToParent,
        }
    }

    const fn carries_call_id(self) -> bool {
        matches!(self, Kind::Call | Kind::Reply)
    }
}

/// One frame.
#[derive(Clone, Debug, PartialEq)]
pub enum Frame {
    /// The run: the spec, this run's secrets, and the settings the runner
    /// cannot read from an environment it does not have. The parent's first
    /// frame, and its only `Start`.
    Start(Start),
    /// The answer to the runner's call `id`.
    Reply { id: u32, reply: WireReply },
    /// Stop the run, as a cancel of the task does. Closing the runner's input
    /// does the same.
    Cancel,
    /// A state-store, load-audit or credential call, numbered by the runner.
    Call { id: u32, call: WireCall },
    /// One `AirwayEvent`, serialized, for the run's event stream.
    Event(WireEvent),
    /// A line from the runner itself.
    Log(WireLog),
    /// The run's outcome; the runner's last frame.
    Done(Done),
}

/// The run, as the parent hands it over.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {
    pub protocol: u32,
    /// The run's `AirwayPipelineSpec`, its destination resolved inline and its
    /// `*_var` references resolved into values by the parent, as the
    /// in-process path hands it to the engine. The runner parses it strictly.
    pub spec: Value,
    /// This run's secrets, by name, and no other run's. Their values are
    /// already in `spec`; the runner holds them to scrub every string it sends
    /// back (events, logs, the outcome's error), since a connector's error can
    /// echo a connection string.
    pub secrets: Secrets,
    pub settings: RunSettings,
}

impl std::fmt::Debug for Start {
    /// Never the spec or a secret's value: both carry credentials.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Start")
            .field("protocol", &self.protocol)
            .field("secrets", &self.secrets)
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

/// Secret values by name. `Debug` prints the names only.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secrets(pub BTreeMap<String, String>);

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

/// What a run is admitted under, which the in-process path reads from the
/// process (`OXY_SOURCE_UPLOAD_ZONE`, the installed prefixes and allowed
/// hosts, the `airway_deployment_config` row) and the runner cannot.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunSettings {
    /// `TaskSpec::Airway`'s spelling; `None` is airway's default.
    pub contract_policy: Option<String>,
    /// `TaskSpec::Airway`'s spelling; `None` is airway's default.
    pub environment: Option<String>,
    /// The workspace's upload zone root (`upload_zone::workspace_zone_root`),
    /// when the deployment has one.
    pub upload_zone_root: Option<String>,
    /// The operator's `OXY_AIRWAY_AMBIENT_READ_PREFIXES`.
    pub ambient_read_prefixes: Vec<String>,
    /// The operator's `OXY_AIRWAY_EGRESS_ALLOW_HOSTS`: the only non-public
    /// hosts the run may reach, at admission and in the engine.
    pub egress_allow_hosts: Vec<String>,
    /// The deployment tier as the parent read it (`deployment_config::load`).
    pub deployment: DeploymentValues,
    /// Whether the parent answers `DestinationDsn`: an `airhouse_managed`
    /// destination, whose credential is minted per (re)connect. Without one
    /// the destination uses the DSN in its spec, as in process.
    pub dsn_provider: bool,
}

/// A call the runner makes on the worker's side of the boundary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum WireCall {
    /// `StateStore::load`.
    StateLoad,
    /// `StateStore::save`: airway's `PipelineState` and `Schema`, as JSON.
    StateSave {
        state: Value,
        schema: Value,
        expected_version: i64,
    },
    /// `StateStore::record_load_start`.
    LoadStarted {
        load_id: String,
        pipeline_name: String,
        schema_hash: String,
    },
    /// `StateStore::record_load_complete`.
    LoadCompleted {
        load_id: String,
        table_counts: BTreeMap<String, u64>,
    },
    /// `StateStore::record_load_partial`.
    LoadPartial {
        load_id: String,
        table_counts: BTreeMap<String, u64>,
    },
    /// `StateStore::record_load_failed`.
    LoadFailed { load_id: String, error: String },
    /// `CredentialProvider::connection_string`: a fresh destination DSN, once
    /// per (re)connect.
    DestinationDsn,
}

/// How the parent answered a call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum WireReply {
    /// `StateLoad`'s answer: airway's `PipelineState` and `Schema`, as JSON.
    Snapshot {
        state: Value,
        schema: Option<Value>,
        version: i64,
    },
    /// A call that returns nothing succeeded.
    Ack,
    /// `DestinationDsn`'s answer.
    Dsn(Dsn),
    Error(WireCallError),
}

/// A destination DSN. `Debug` does not print it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Dsn(pub String);

impl std::fmt::Debug for Dsn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Dsn(..)")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireCallError {
    pub class: ErrorClass,
    pub message: String,
}

/// The engine error a state-store failure was, so the runner raises the same
/// one: `State` is the optimistic-concurrency conflict the engine reloads on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorClass {
    State,
    Transient,
    Other,
}

/// One serialized `AirwayEvent`. The parent parses it back into the type, so
/// an event the stream does not know is refused, and stamps its `ts`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireEvent {
    pub event: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireLog {
    pub level: LogLevel,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Done {
    pub outcome: WireOutcome,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum WireOutcome {
    /// The load committed: airway's `LoadInfo`, as JSON.
    Loaded { load_info: Value },
    /// The run failed, with the error the in-process path would report.
    Failed { error: String },
}

impl Done {
    pub fn failed(error: impl Into<String>) -> Self {
        Done {
            outcome: WireOutcome::Failed {
                error: error.into(),
            },
        }
    }
}

/// Why a frame was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireError {
    /// `length` is over the reader's cap.
    Oversized {
        len: u32,
        max: u32,
    },
    /// `length` cannot even hold the kind and the call id.
    TooShort(u32),
    /// The bytes end inside a frame.
    Truncated,
    /// Bytes follow the one frame a buffer was to hold. Only [`decode`]
    /// raises it.
    TrailingBytes,
    UnknownKind(u8),
    /// A kind that travels the other way.
    WrongDirection(u8),
    /// A call id on a frame that takes none.
    StrayCallId {
        kind: u8,
        id: u32,
    },
    /// The payload does not parse into its kind's struct.
    Malformed(String),
    Io(String),
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WireError::Oversized { len, max } => write!(f, "frame of {len} bytes, over {max}"),
            WireError::TooShort(len) => write!(f, "frame length {len} under the header"),
            WireError::Truncated => f.write_str("frame truncated"),
            WireError::TrailingBytes => f.write_str("bytes after the frame"),
            WireError::UnknownKind(kind) => write!(f, "unknown frame kind {kind:#04x}"),
            WireError::WrongDirection(kind) => {
                write!(f, "frame kind {kind:#04x} sent the wrong way")
            }
            WireError::StrayCallId { kind, id } => {
                write!(f, "frame kind {kind:#04x} carries call id {id}")
            }
            WireError::Malformed(why) => write!(f, "malformed frame: {why}"),
            WireError::Io(why) => write!(f, "stream: {why}"),
        }
    }
}

impl std::error::Error for WireError {}

fn malformed(why: impl std::fmt::Display) -> WireError {
    WireError::Malformed(why.to_string())
}

impl Frame {
    pub fn kind(&self) -> Kind {
        match self {
            Frame::Start(_) => Kind::Start,
            Frame::Reply { .. } => Kind::Reply,
            Frame::Cancel => Kind::Cancel,
            Frame::Call { .. } => Kind::Call,
            Frame::Event(_) => Kind::Event,
            Frame::Log(_) => Kind::Log,
            Frame::Done(_) => Kind::Done,
        }
    }

    fn call_id(&self) -> u32 {
        match self {
            Frame::Reply { id, .. } | Frame::Call { id, .. } => *id,
            _ => 0,
        }
    }

    fn payload(&self) -> Result<Vec<u8>, WireError> {
        let json = match self {
            Frame::Cancel => return Ok(Vec::new()),
            Frame::Start(start) => serde_json::to_vec(start),
            Frame::Reply { reply, .. } => serde_json::to_vec(reply),
            Frame::Call { call, .. } => serde_json::to_vec(call),
            Frame::Event(event) => serde_json::to_vec(event),
            Frame::Log(log) => serde_json::to_vec(log),
            Frame::Done(done) => serde_json::to_vec(done),
        };
        json.map_err(malformed)
    }

    /// The frame's bytes. `Oversized`, with the `length` it would carry, when
    /// it is over the cap of the side that will read it, which would refuse it.
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        self.encode_capped(self.kind().direction().max_frame())
    }

    fn encode_capped(&self, max: u32) -> Result<Vec<u8>, WireError> {
        let payload = self.payload()?;
        let len = u32::try_from(payload.len())
            .ok()
            .and_then(|n| n.checked_add(LENGTH_OVERHEAD))
            .filter(|len| *len <= max)
            .ok_or(WireError::Oversized {
                len: u32::try_from(payload.len())
                    .map_or(u32::MAX, |n| n.saturating_add(LENGTH_OVERHEAD)),
                max,
            })?;
        let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
        out.extend_from_slice(&len.to_be_bytes());
        out.push(self.kind() as u8);
        out.extend_from_slice(&self.call_id().to_be_bytes());
        out.extend_from_slice(&payload);
        Ok(out)
    }

    fn from_parts(kind: Kind, id: u32, payload: &[u8]) -> Result<Frame, WireError> {
        fn json<T: serde::de::DeserializeOwned>(payload: &[u8]) -> Result<T, WireError> {
            serde_json::from_slice(payload).map_err(malformed)
        }
        Ok(match kind {
            Kind::Start => Frame::Start(json(payload)?),
            Kind::Reply => Frame::Reply {
                id,
                reply: json(payload)?,
            },
            Kind::Cancel if payload.is_empty() => Frame::Cancel,
            Kind::Cancel => return Err(malformed("a frame with no payload carries one")),
            Kind::Call => Frame::Call {
                id,
                call: json(payload)?,
            },
            Kind::Event => Frame::Event(json(payload)?),
            Kind::Log => Frame::Log(json(payload)?),
            Kind::Done => Frame::Done(json(payload)?),
        })
    }
}

/// A frame's header, checked against the reader's direction and cap.
struct Header {
    kind: Kind,
    id: u32,
    payload_len: u32,
}

fn parse_header(head: [u8; HEADER_LEN], direction: Direction) -> Result<Header, WireError> {
    let [l0, l1, l2, l3, byte, i0, i1, i2, i3] = head;
    let len = u32::from_be_bytes([l0, l1, l2, l3]);
    if len < LENGTH_OVERHEAD {
        return Err(WireError::TooShort(len));
    }
    let max = direction.max_frame();
    if len > max {
        return Err(WireError::Oversized { len, max });
    }
    let kind = Kind::of(byte).ok_or(WireError::UnknownKind(byte))?;
    if kind.direction() != direction {
        return Err(WireError::WrongDirection(byte));
    }
    let id = u32::from_be_bytes([i0, i1, i2, i3]);
    if id != 0 && !kind.carries_call_id() {
        return Err(WireError::StrayCallId { kind: byte, id });
    }
    Ok(Header {
        kind,
        id,
        payload_len: len - LENGTH_OVERHEAD,
    })
}

/// Exactly one frame travelling `direction`, from `bytes`. The loops read a
/// stream ([`read_frame`]); the tests decode whole buffers with this.
pub fn decode(direction: Direction, bytes: &[u8]) -> Result<Frame, WireError> {
    let (head, rest) = bytes
        .split_first_chunk::<HEADER_LEN>()
        .ok_or(WireError::Truncated)?;
    let header = parse_header(*head, direction)?;
    match rest.len().cmp(&(header.payload_len as usize)) {
        std::cmp::Ordering::Less => Err(WireError::Truncated),
        std::cmp::Ordering::Greater => Err(WireError::TrailingBytes),
        std::cmp::Ordering::Equal => Frame::from_parts(header.kind, header.id, rest),
    }
}

/// The next frame travelling `direction` from `reader`; `None` at a clean end
/// of stream between frames. The payload is read as it arrives, never
/// allocated from the declared length up front.
pub async fn read_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
    direction: Direction,
) -> Result<Option<Frame>, WireError> {
    let mut head = [0u8; HEADER_LEN];
    let mut filled = 0;
    while filled < HEADER_LEN {
        let read = reader
            .read(&mut head[filled..])
            .await
            .map_err(|e| WireError::Io(e.to_string()))?;
        match (read, filled) {
            (0, 0) => return Ok(None),
            (0, _) => return Err(WireError::Truncated),
            _ => filled += read,
        }
    }
    let header = parse_header(head, direction)?;
    let mut payload = Vec::new();
    reader
        .take(u64::from(header.payload_len))
        .read_to_end(&mut payload)
        .await
        .map_err(|e| WireError::Io(e.to_string()))?;
    if payload.len() != header.payload_len as usize {
        return Err(WireError::Truncated);
    }
    Frame::from_parts(header.kind, header.id, &payload).map(Some)
}

/// Write `frame` whole and flush it, so a reader never waits on a frame that
/// sits in a buffer.
pub async fn write_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    frame: &Frame,
) -> Result<(), WireError> {
    let bytes = frame.encode()?;
    let io = |e: std::io::Error| WireError::Io(e.to_string());
    writer.write_all(&bytes).await.map_err(io)?;
    writer.flush().await.map_err(io)
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
