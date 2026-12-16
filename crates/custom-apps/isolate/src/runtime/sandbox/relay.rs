//! The two relays: what turns a `HostCall` into a frame on one side of the
//! socket and back into a `HostCall` on the other, and the caps that span
//! frames. No I/O here, so each rule is tested without a socket.
//!
//! The parent relay ends at the broker's existing channel: the call it makes is
//! serviced by `host_call_task::spawn_host_call`, so the capability gate, the
//! environment policy, the span, the call trace and the failure note run in the
//! parent exactly where they run today, before the child sees a reply.

use std::collections::{HashMap, HashSet};

use tokio::sync::oneshot;

use super::super::host_call::HostCall;
use super::super::ops::{HostReply, MAX_CAPTURED_LOGS};
use super::wire::{Done, Frame, Hello, PROTOCOL_VERSION, WireCall, WireError, WireLog, WireReply};
use oxy_custom_apps_runtime::function_ctx::{FnResponse, RuntimeError};
use oxy_custom_apps_runtime::host_error::HostError;
use oxy_custom_apps_runtime::log_line::LogLine;

/// How many of one invocation's calls may await a reply at once. A function
/// that `Promise.all`s more than this is an outlier or a flood.
pub(super) const MAX_CALLS_IN_FLIGHT: usize = 4096;
/// The most bytes a child may send in one invocation.
pub(super) const MAX_BYTES_FROM_CHILD: u64 = 1024 * 1024 * 1024;
/// The most `Log` frames a child may send: its own cap, and the one marker
/// line that says the rest were suppressed (`ops::log_action`). Re-applied
/// here because the child's count is not to be trusted.
pub(super) const MAX_LOG_FRAMES: usize = MAX_CAPTURED_LOGS + 1;

/// Why a child is ended.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Violation {
    Wire(WireError),
    VersionMismatch(u32),
    /// A frame where the protocol has no place for it.
    OutOfOrder(&'static str),
    DuplicateCallId(u32),
    UnknownCallId(u32),
    TooManyInFlight,
    TooManyBytes,
    TooManyLogs,
    /// A result only the parent can decide (admission, its timers, its cancel).
    ParentsResult,
}

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Violation::Wire(error) => error.fmt(f),
            Violation::VersionMismatch(got) => {
                write!(f, "protocol version {got}, not {PROTOCOL_VERSION}")
            }
            Violation::OutOfOrder(what) => write!(f, "{what} out of order"),
            Violation::DuplicateCallId(id) => write!(f, "call id {id} already in flight"),
            Violation::UnknownCallId(id) => write!(f, "reply to unknown call id {id}"),
            Violation::TooManyInFlight => {
                write!(f, "more than {MAX_CALLS_IN_FLIGHT} calls in flight")
            }
            Violation::TooManyBytes => write!(f, "more than {MAX_BYTES_FROM_CHILD} bytes sent"),
            Violation::TooManyLogs => write!(f, "more than {MAX_LOG_FRAMES} log lines"),
            Violation::ParentsResult => f.write_str("a result only the parent decides"),
        }
    }
}

impl From<WireError> for Violation {
    fn from(error: WireError) -> Self {
        Violation::Wire(error)
    }
}

/// The child's side: a call from the isolate becomes a `Call` frame, and the
/// parent's `Reply` answers the call's channel.
#[derive(Default)]
pub(super) struct ChildRelay {
    last_id: u32,
    pending: HashMap<u32, HostReply>,
}

impl ChildRelay {
    /// Number `call` and keep its reply channel until the parent answers.
    pub(super) fn call_frame(&mut self, call: HostCall) -> Frame {
        let (call, reply) = WireCall::from_host_call(call);
        // 0 is "no call"; ids start at 1.
        self.last_id = self.last_id.checked_add(1).unwrap_or(1);
        let id = self.last_id;
        self.pending.insert(id, reply);
        Frame::Call { id, call }
    }

    /// Answer call `id`. A reply to no pending call ends the child.
    pub(super) fn answer(&mut self, id: u32, reply: WireReply) -> Result<(), Violation> {
        let channel = self
            .pending
            .remove(&id)
            .ok_or(Violation::UnknownCallId(id))?;
        if let Some(result) = reply.into_result()? {
            // The isolate may have gone; its answer has nowhere to land.
            let _ = channel.send(result);
        }
        Ok(())
    }
}

/// Where the parent is in one child's life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    AwaitingHello,
    Started,
    Ready,
    Done,
}

/// The reply a parent-side call resolves to; `Err` when the broker dropped it.
pub(super) type ReplyRx = oneshot::Receiver<Result<serde_json::Value, HostError>>;

/// The parent's side: a `Call` frame becomes a `HostCall` for the broker, and
/// the broker's reply a `Reply` frame. Every frame the child sends passes
/// through here, and each rule it breaks ends the child.
pub(super) struct ParentRelay {
    phase: Phase,
    in_flight: HashSet<u32>,
    bytes: u64,
    logs: usize,
}

impl Default for ParentRelay {
    fn default() -> Self {
        Self {
            phase: Phase::AwaitingHello,
            in_flight: HashSet::new(),
            bytes: 0,
            logs: 0,
        }
    }
}

impl ParentRelay {
    /// Count `size` bytes received toward the invocation's cap.
    pub(super) fn count_bytes(&mut self, size: usize) -> Result<(), Violation> {
        self.bytes = self.bytes.saturating_add(size as u64);
        match self.bytes > MAX_BYTES_FROM_CHILD {
            true => Err(Violation::TooManyBytes),
            false => Ok(()),
        }
    }

    fn expect(&self, phase: Phase, what: &'static str) -> Result<(), Violation> {
        match self.phase == phase {
            true => Ok(()),
            false => Err(Violation::OutOfOrder(what)),
        }
    }

    /// The child's first frame.
    pub(super) fn hello(&mut self, hello: &Hello) -> Result<(), Violation> {
        self.expect(Phase::AwaitingHello, "Hello")?;
        if hello.protocol != PROTOCOL_VERSION {
            return Err(Violation::VersionMismatch(hello.protocol));
        }
        self.phase = Phase::Started;
        Ok(())
    }

    /// The isolate is built; calls may follow.
    pub(super) fn ready(&mut self) -> Result<(), Violation> {
        self.expect(Phase::Started, "Ready")?;
        self.phase = Phase::Ready;
        Ok(())
    }

    /// The `HostCall` a `Call` frame describes, for the broker, and where its
    /// reply arrives.
    pub(super) fn host_call(
        &mut self,
        id: u32,
        call: WireCall,
    ) -> Result<(HostCall, ReplyRx), Violation> {
        self.expect(Phase::Ready, "Call")?;
        if self.in_flight.contains(&id) {
            return Err(Violation::DuplicateCallId(id));
        }
        if self.in_flight.len() >= MAX_CALLS_IN_FLIGHT {
            return Err(Violation::TooManyInFlight);
        }
        let (reply, rx) = oneshot::channel();
        let call = call.into_host_call(reply)?;
        self.in_flight.insert(id);
        Ok((call, rx))
    }

    /// The `Reply` frame for call `id`; `None` when the broker dropped it.
    pub(super) fn reply_frame(
        &mut self,
        id: u32,
        result: Option<Result<serde_json::Value, HostError>>,
    ) -> Frame {
        self.in_flight.remove(&id);
        Frame::Reply {
            id,
            reply: WireReply::of(result),
        }
    }

    /// A line the function logged.
    pub(super) fn log(&mut self, log: WireLog) -> Result<LogLine, Violation> {
        self.expect(Phase::Ready, "Log")?;
        self.logs += 1;
        if self.logs > MAX_LOG_FRAMES {
            return Err(Violation::TooManyLogs);
        }
        Ok(LogLine {
            level: log.level,
            message: log.message,
        })
    }

    /// The run's result, and the child's own setup time. Before `Ready` only
    /// when the isolate could not be built.
    pub(super) fn done(
        &mut self,
        done: Done,
    ) -> Result<(Result<FnResponse, RuntimeError>, Option<u32>), Violation> {
        if !matches!(self.phase, Phase::Started | Phase::Ready) {
            return Err(Violation::OutOfOrder("Done"));
        }
        if let super::wire::WireOutcome::Error(error) = &done.outcome
            && error.is_the_parents()
        {
            return Err(Violation::ParentsResult);
        }
        self.phase = Phase::Done;
        let init_ms = done.init_ms;
        Ok((done.into_result(), init_ms))
    }
}

#[cfg(test)]
#[path = "relay_tests.rs"]
mod tests;
