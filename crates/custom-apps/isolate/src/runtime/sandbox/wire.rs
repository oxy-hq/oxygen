//! The frames between a function's parent (serve or worker) and the child its
//! isolate runs in, and the codec for them
//! (`internal-docs/custom-app-function-sandbox.md` §4).
//!
//! A frame is `u32 length | u8 kind | u32 call id | payload`, big-endian, where
//! `length` counts everything after itself. Control payloads are JSON; the
//! artifact and the request body travel as raw bytes. Only `Call` and `Reply`
//! carry a call id; every other frame carries 0.
//!
//! **The wire has its own types.** `HostCall`, `HostError` and `RuntimeError`
//! are converted to them field by field (`super::convert`), into structs that exist only for the
//! wire, so a change to a domain type cannot change the protocol by accident:
//! it fails to compile here instead. The domain errors do not derive
//! `Serialize`, and should not.
//!
//! **The parent reads every frame as hostile.** The decoder refuses, before it
//! allocates, a length over the reading side's cap; it refuses an unknown kind,
//! a kind that travels the other way, a call id on a frame that takes none, and
//! a payload that does not parse into exactly its struct (`deny_unknown_fields`).
//! The per-invocation caps (calls in flight, bytes, log lines) are the relay's
//! (`super::relay`), because they span frames.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt};

/// Sent in `Hello`. A child speaking another version is ended: parent and
/// child ship in one binary, so a mismatch is a bug, not a negotiation.
/// 2: `Limits` carries `timeout_ms`, for `ctx.sleep`.
pub(crate) const PROTOCOL_VERSION: u32 = 2;

/// `length`, `kind` and `call id`.
pub(super) const HEADER_LEN: usize = 9;
/// What `length` counts beyond the payload: the kind and the call id.
const LENGTH_OVERHEAD: u32 = 5;

/// The largest frame a child may send. A host-op payload (a warehouse insert,
/// a stored file, an email with attachments) or the function's response; the
/// request body the route accepts is 32 MiB (`FUNCTION_BODY_LIMIT`), and this
/// leaves room for a payload of that size, encoded.
pub(super) const MAX_FRAME_FROM_CHILD: u32 = 128 * 1024 * 1024;
/// The largest frame a parent may send: the artifact, the request body, or a
/// host op's reply, which can carry `ctx.queryStream`'s million rows.
pub(super) const MAX_FRAME_FROM_PARENT: u32 = 1024 * 1024 * 1024;

/// Which way a frame travels, and so which kinds a reader accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
    /// Parent to child: `Start`, `Artifact`, `Body`, `Reply`, `Terminate`.
    ToChild,
    /// Child to parent: `Hello`, `Ready`, `Call`, `Log`, `Done`.
    ToParent,
}

impl Direction {
    /// The largest `length` a reader on this direction accepts.
    pub(super) const fn max_frame(self) -> u32 {
        match self {
            Direction::ToChild => MAX_FRAME_FROM_PARENT,
            Direction::ToParent => MAX_FRAME_FROM_CHILD,
        }
    }
}

/// A frame's kind byte. Parent-to-child kinds are below `0x10`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum Kind {
    Start = 0x01,
    Artifact = 0x02,
    Body = 0x03,
    Reply = 0x04,
    Terminate = 0x05,
    Hello = 0x11,
    Ready = 0x12,
    Call = 0x13,
    Log = 0x14,
    Done = 0x15,
}

impl Kind {
    pub(super) const ALL: [Kind; 10] = [
        Kind::Start,
        Kind::Artifact,
        Kind::Body,
        Kind::Reply,
        Kind::Terminate,
        Kind::Hello,
        Kind::Ready,
        Kind::Call,
        Kind::Log,
        Kind::Done,
    ];

    fn of(byte: u8) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| *kind as u8 == byte)
    }

    pub(super) const fn direction(self) -> Direction {
        match (self as u8) < 0x10 {
            true => Direction::ToChild,
            false => Direction::ToParent,
        }
    }

    const fn carries_call_id(self) -> bool {
        matches!(self, Kind::Call | Kind::Reply)
    }
}

/// One frame.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Frame {
    /// The invocation: `ctx`, the request without its body, the limits.
    Start(Start),
    /// The bundled function module, as bytes.
    Artifact(Vec<u8>),
    /// The request body, as bytes.
    Body(Vec<u8>),
    /// The answer to the child's call `id`.
    Reply { id: u32, reply: WireReply },
    /// Stop the isolate, as a timeout or a cancel does.
    Terminate,
    /// The child's first frame.
    Hello(Hello),
    /// The isolate is built.
    Ready,
    /// A `ctx.*` call, numbered by the child.
    Call { id: u32, call: WireCall },
    /// A `console.*` / `ctx.log` line.
    Log(WireLog),
    /// The run's result; the child's last frame.
    Done(Done),
}

/// The invocation, minus the bytes `Artifact` and `Body` carry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Start {
    /// `ctx`, serialized by the parent as the isolate reads it. The child
    /// passes it through without parsing it.
    pub(super) ctx: String,
    pub(super) method: String,
    pub(super) headers: BTreeMap<String, String>,
    pub(super) limits: Limits,
}

/// The limits a child needs and cannot read from an environment it does not
/// have.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Limits {
    /// The isolate's heap ceiling; `None` for none (`heap_limit_bytes`).
    pub(super) heap_limit_bytes: Option<u64>,
    /// The run's wall-clock timeout, which the child's `ctx.sleep` may not
    /// pass (`runtime::sleep`). The parent still enforces it.
    pub(super) timeout_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Hello {
    pub(super) protocol: u32,
    pub(super) pid: u32,
    pub(super) sandbox: SandboxReport,
}

/// What OS sandbox the child applied to itself (stage 3). Nothing yet.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SandboxReport {
    pub(super) seccomp: bool,
    pub(super) landlock_abi: Option<u32>,
    pub(super) uid: Option<u32>,
}

/// A `ctx.*` call: its registry family, the sub-op the isolate named, and its
/// arguments. Never the org, app, identity or capabilities: those are the
/// parent's host's, as no op argument carries them today.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WireCall {
    pub(super) family: String,
    pub(super) op: Option<String>,
    pub(super) payload: serde_json::Value,
}

/// How the parent answered a call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum WireReply {
    Value(serde_json::Value),
    Error(WireHostError),
    /// The parent's broker dropped the call unanswered (the run is over). The
    /// child drops its reply channel, so the isolate sees what it sees today.
    Dropped,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WireHostError {
    pub(super) kind: WireHostErrorKind,
    pub(super) message: String,
}

/// `HostErrorKind`, as the wire spells it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum WireHostErrorKind {
    /// The area as `convert::AREAS` spells it.
    CapabilityMissing(String),
    Held,
    Refused,
    Backend,
    Threw,
    Internal,
    MemoryLimit,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WireLog {
    pub(super) level: String,
    pub(super) message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Done {
    pub(super) outcome: WireOutcome,
    /// The child's own setup, from `Start` to the tenant's first line
    /// (`InvocationMeters::init_ms`); `None` when tenant code never ran. The
    /// heap-limit flag needs no field: it is the `out_of_memory` error.
    pub(super) init_ms: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum WireOutcome {
    Response {
        status: u16,
        body: String,
        read_clock: bool,
        read_random: bool,
    },
    Error(WireRuntimeError),
}

/// `RuntimeError`, as the wire spells it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum WireRuntimeError {
    Js(String),
    Cancelled,
    Timeout,
    OutOfMemory,
    CpuLimit(u64),
    Overloaded,
    Internal(String),
}

/// Why a frame was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum WireError {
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
    /// raises it, and only the tests decode a buffer.
    #[cfg_attr(not(test), allow(dead_code))]
    TrailingBytes,
    UnknownKind(u8),
    /// A kind that travels the other way.
    WrongDirection(u8),
    /// A call id on a frame that takes none.
    StrayCallId {
        kind: u8,
        id: u32,
    },
    /// The payload does not parse into its kind's struct, or names a call no
    /// `HostCall` is.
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
            WireError::Io(why) => write!(f, "socket: {why}"),
        }
    }
}

pub(super) fn malformed(why: impl std::fmt::Display) -> WireError {
    WireError::Malformed(why.to_string())
}

impl Frame {
    pub(super) fn kind(&self) -> Kind {
        match self {
            Frame::Start(_) => Kind::Start,
            Frame::Artifact(_) => Kind::Artifact,
            Frame::Body(_) => Kind::Body,
            Frame::Reply { .. } => Kind::Reply,
            Frame::Terminate => Kind::Terminate,
            Frame::Hello(_) => Kind::Hello,
            Frame::Ready => Kind::Ready,
            Frame::Call { .. } => Kind::Call,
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
            Frame::Artifact(bytes) | Frame::Body(bytes) => return Ok(bytes.clone()),
            Frame::Terminate | Frame::Ready => return Ok(Vec::new()),
            Frame::Start(start) => serde_json::to_vec(start),
            Frame::Reply { reply, .. } => serde_json::to_vec(reply),
            Frame::Hello(hello) => serde_json::to_vec(hello),
            Frame::Call { call, .. } => serde_json::to_vec(call),
            Frame::Log(log) => serde_json::to_vec(log),
            Frame::Done(done) => serde_json::to_vec(done),
        };
        json.map_err(malformed)
    }

    /// The frame's bytes. `Oversized` when it is over the cap of the side that
    /// will read it, which would refuse it.
    pub(super) fn encode(&self) -> Result<Vec<u8>, WireError> {
        let payload = self.payload()?;
        let max = self.kind().direction().max_frame();
        let len = u32::try_from(payload.len())
            .ok()
            .and_then(|n| n.checked_add(LENGTH_OVERHEAD))
            .filter(|len| *len <= max)
            .ok_or(WireError::Oversized {
                len: u32::try_from(payload.len()).unwrap_or(u32::MAX),
                max,
            })?;
        let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
        out.extend_from_slice(&len.to_be_bytes());
        out.push(self.kind() as u8);
        out.extend_from_slice(&self.call_id().to_be_bytes());
        out.extend_from_slice(&payload);
        Ok(out)
    }

    fn from_parts(kind: Kind, id: u32, payload: Vec<u8>) -> Result<Frame, WireError> {
        fn json<T: serde::de::DeserializeOwned>(payload: &[u8]) -> Result<T, WireError> {
            serde_json::from_slice(payload).map_err(malformed)
        }
        let empty = |frame: Frame| match payload.is_empty() {
            true => Ok(frame),
            false => Err(malformed("a frame with no payload carries one")),
        };
        Ok(match kind {
            Kind::Start => Frame::Start(json(&payload)?),
            Kind::Artifact => Frame::Artifact(payload),
            Kind::Body => Frame::Body(payload),
            Kind::Reply => Frame::Reply {
                id,
                reply: json(&payload)?,
            },
            Kind::Terminate => empty(Frame::Terminate)?,
            Kind::Hello => Frame::Hello(json(&payload)?),
            Kind::Ready => empty(Frame::Ready)?,
            Kind::Call => Frame::Call {
                id,
                call: json(&payload)?,
            },
            Kind::Log => Frame::Log(json(&payload)?),
            Kind::Done => Frame::Done(json(&payload)?),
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
    let [l0, l1, l2, l3, kind, i0, i1, i2, i3] = head;
    let len = u32::from_be_bytes([l0, l1, l2, l3]);
    if len < LENGTH_OVERHEAD {
        return Err(WireError::TooShort(len));
    }
    let max = direction.max_frame();
    if len > max {
        return Err(WireError::Oversized { len, max });
    }
    let byte = kind;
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

/// Exactly one frame travelling `direction`, from `bytes`. The sessions read
/// a stream ([`read_frame`]); the tests decode whole buffers with this.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn decode(direction: Direction, bytes: &[u8]) -> Result<Frame, WireError> {
    let (head, rest) = bytes
        .split_first_chunk::<HEADER_LEN>()
        .ok_or(WireError::Truncated)?;
    let header = parse_header(*head, direction)?;
    let payload_len = header.payload_len as usize;
    match rest.len().cmp(&payload_len) {
        std::cmp::Ordering::Less => Err(WireError::Truncated),
        std::cmp::Ordering::Greater => Err(WireError::TrailingBytes),
        std::cmp::Ordering::Equal => Frame::from_parts(header.kind, header.id, rest.to_vec()),
    }
}

/// The next frame travelling `direction` from `reader`, and its size on the
/// wire; `None` at a clean end of stream between frames. The payload is read
/// as it arrives, never allocated from the declared length up front.
pub(super) async fn read_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
    direction: Direction,
) -> Result<Option<(Frame, usize)>, WireError> {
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
    let size = HEADER_LEN + payload.len();
    Ok(Some((
        Frame::from_parts(header.kind, header.id, payload)?,
        size,
    )))
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
