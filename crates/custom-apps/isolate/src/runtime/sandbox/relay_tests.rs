//! The relays' rules, one at a time, with no socket: what each side does with
//! a call, a reply, and every frame the protocol has no place for.

use super::super::wire::{
    Direction, SandboxReport, WireHostError, WireHostErrorKind, WireOutcome, WireRuntimeError,
    decode,
};
use super::*;

fn query(
    sql: &str,
) -> (
    HostCall,
    oneshot::Receiver<Result<serde_json::Value, HostError>>,
) {
    let (reply, rx) = oneshot::channel();
    let call = HostCall::Query {
        sql: sql.into(),
        reply,
    };
    (call, rx)
}

fn hello(protocol: u32) -> Hello {
    Hello {
        protocol,
        pid: 1,
        sandbox: SandboxReport::default(),
    }
}

/// A parent relay past `Ready`, as every call finds it.
fn ready() -> ParentRelay {
    let mut relay = ParentRelay::default();
    relay.hello(&hello(PROTOCOL_VERSION)).unwrap();
    relay.ready().unwrap();
    relay
}

fn wire_query() -> WireCall {
    WireCall {
        family: "query".into(),
        op: None,
        payload: serde_json::json!("select 1"),
    }
}

fn done(outcome: WireOutcome) -> Done {
    Done {
        outcome,
        init_ms: Some(3),
    }
}

/// One call, end to end through both relays and the codec: the parent's
/// broker sees the call the isolate made, and the isolate the broker's answer.
#[tokio::test]
async fn a_call_crosses_and_its_reply_comes_back() {
    let mut child = ChildRelay::default();
    let mut parent = ready();
    let (call, isolate_rx) = query("select 42");
    let bytes = child.call_frame(call).encode().unwrap();
    let Ok(Frame::Call { id, call }) = decode(Direction::ToParent, &bytes) else {
        panic!("not a call frame");
    };
    let (host_call, broker_rx) = parent.host_call(id, call).unwrap();
    let HostCall::Query { sql, reply } = host_call else {
        panic!("not the query the isolate made");
    };
    assert_eq!(sql, "select 42");
    reply.send(Ok(serde_json::json!({ "rows": [] }))).unwrap();
    let answer = broker_rx.await.ok();
    let bytes = parent.reply_frame(id, answer).encode().unwrap();
    let Ok(Frame::Reply { id, reply }) = decode(Direction::ToChild, &bytes) else {
        panic!("not a reply frame");
    };
    child.answer(id, reply).unwrap();
    assert_eq!(
        isolate_rx.await.unwrap(),
        Ok(serde_json::json!({ "rows": [] }))
    );
}

/// The error crosses with its kind, not only its words: the parent's
/// classifiers decide on the kind (`host_error`).
#[tokio::test]
async fn a_failed_call_keeps_its_kind() {
    let mut child = ChildRelay::default();
    let (call, rx) = query("x");
    let Frame::Call { id, .. } = child.call_frame(call) else {
        panic!("not a call frame");
    };
    let refusal = HostError::held("HeldInStaging: not in staging");
    child
        .answer(id, WireReply::Error(WireHostError::of(&refusal)))
        .unwrap();
    assert_eq!(rx.await.unwrap(), Err(refusal));
}

/// A call the parent's broker dropped is dropped on the child too, so the
/// isolate sees the closed channel it sees today.
#[tokio::test]
async fn a_dropped_call_closes_the_isolates_channel() {
    let mut child = ChildRelay::default();
    let (call, rx) = query("x");
    let Frame::Call { id, .. } = child.call_frame(call) else {
        panic!("not a call frame");
    };
    child.answer(id, WireReply::Dropped).unwrap();
    assert!(rx.await.is_err());
}

#[test]
fn calls_are_numbered_from_one() {
    let mut child = ChildRelay::default();
    let ids: Vec<u32> = (0..3)
        .map(|_| match child.call_frame(query("x").0) {
            Frame::Call { id, .. } => id,
            _ => 0,
        })
        .collect();
    assert_eq!(ids, [1, 2, 3]);
}

#[test]
fn a_reply_to_no_pending_call_ends_the_child() {
    let mut child = ChildRelay::default();
    assert_eq!(
        child.answer(9, WireReply::Dropped),
        Err(Violation::UnknownCallId(9))
    );
    let Frame::Call { id, .. } = child.call_frame(query("x").0) else {
        panic!("not a call frame");
    };
    child.answer(id, WireReply::Dropped).unwrap();
    assert_eq!(
        child.answer(id, WireReply::Dropped),
        Err(Violation::UnknownCallId(id)),
        "a second reply to one call"
    );
}

#[test]
fn a_reply_with_an_unknown_capability_area_ends_the_child() {
    let mut child = ChildRelay::default();
    let Frame::Call { id, .. } = child.call_frame(query("x").0) else {
        panic!("not a call frame");
    };
    let reply = WireReply::Error(WireHostError {
        kind: WireHostErrorKind::CapabilityMissing("filesystem".into()),
        message: "no".into(),
    });
    assert!(matches!(
        child.answer(id, reply),
        Err(Violation::Wire(WireError::Malformed(_)))
    ));
}

#[test]
fn the_child_speaks_first_and_in_order() {
    let mut relay = ParentRelay::default();
    assert_eq!(relay.ready(), Err(Violation::OutOfOrder("Ready")));
    assert!(matches!(
        relay.host_call(1, wire_query()),
        Err(Violation::OutOfOrder("Call"))
    ));
    assert_eq!(
        relay
            .log(WireLog {
                level: "info".into(),
                message: "x".into()
            })
            .map(|_| ()),
        Err(Violation::OutOfOrder("Log"))
    );
    assert!(matches!(
        relay.done(done(WireOutcome::Error(WireRuntimeError::Js("x".into())))),
        Err(Violation::OutOfOrder("Done"))
    ));
    relay.hello(&hello(PROTOCOL_VERSION)).unwrap();
    assert_eq!(
        relay.hello(&hello(PROTOCOL_VERSION)),
        Err(Violation::OutOfOrder("Hello")),
        "a second Hello"
    );
    assert!(
        matches!(
            relay.host_call(1, wire_query()),
            Err(Violation::OutOfOrder("Call"))
        ),
        "a call before the isolate is built"
    );
}

#[test]
fn another_protocol_version_ends_the_child() {
    let mut relay = ParentRelay::default();
    assert_eq!(
        relay.hello(&hello(PROTOCOL_VERSION + 1)),
        Err(Violation::VersionMismatch(PROTOCOL_VERSION + 1))
    );
}

/// An isolate that never built reports before `Ready`; nothing follows `Done`.
#[test]
fn done_may_come_before_ready_and_nothing_after_it() {
    let mut relay = ParentRelay::default();
    relay.hello(&hello(PROTOCOL_VERSION)).unwrap();
    let failed = done(WireOutcome::Error(WireRuntimeError::Internal(
        "bootstrap failed".into(),
    )));
    let (result, init_ms) = relay.done(failed).unwrap();
    assert!(matches!(result, Err(RuntimeError::Internal(_))));
    assert_eq!(init_ms, Some(3));
    assert_eq!(relay.ready(), Err(Violation::OutOfOrder("Ready")));
}

#[test]
fn a_call_id_in_flight_cannot_be_reused_until_answered() {
    let mut relay = ready();
    relay.host_call(5, wire_query()).unwrap();
    assert!(matches!(
        relay.host_call(5, wire_query()),
        Err(Violation::DuplicateCallId(5))
    ));
    relay.reply_frame(5, None);
    relay.host_call(5, wire_query()).unwrap();
}

#[test]
fn calls_in_flight_are_capped() {
    let mut relay = ready();
    for id in 0..MAX_CALLS_IN_FLIGHT as u32 {
        relay.host_call(id, wire_query()).unwrap();
    }
    assert!(matches!(
        relay.host_call(u32::MAX, wire_query()),
        Err(Violation::TooManyInFlight)
    ));
    relay.reply_frame(0, None);
    relay.host_call(u32::MAX, wire_query()).unwrap();
}

#[test]
fn bytes_per_invocation_are_capped() {
    let mut relay = ParentRelay::default();
    relay.count_bytes(MAX_BYTES_FROM_CHILD as usize).unwrap();
    assert_eq!(relay.count_bytes(1), Err(Violation::TooManyBytes));
}

/// The child's own cap is the buffer plus its one marker line; the parent
/// re-applies it rather than trusting it.
#[test]
fn log_lines_are_capped_again_in_the_parent() {
    let mut relay = ready();
    let line = || WireLog {
        level: "info".into(),
        message: "x".into(),
    };
    for _ in 0..MAX_LOG_FRAMES {
        relay.log(line()).unwrap();
    }
    assert_eq!(relay.log(line()).map(|_| ()), Err(Violation::TooManyLogs));
}

/// Admission, the timers and the cancel are the parent's to decide; a child
/// that claims one is lying about its run (a shed, for one, never pages).
#[test]
fn a_child_cannot_report_what_only_the_parent_decides() {
    for error in [
        WireRuntimeError::Cancelled,
        WireRuntimeError::Timeout,
        WireRuntimeError::CpuLimit(1),
        WireRuntimeError::Overloaded,
    ] {
        let mut relay = ready();
        assert_eq!(
            relay
                .done(done(WireOutcome::Error(error.clone())))
                .map(|_| ()),
            Err(Violation::ParentsResult),
            "{error:?}"
        );
    }
    for error in [
        WireRuntimeError::Js("x".into()),
        WireRuntimeError::OutOfMemory,
        WireRuntimeError::Internal("x".into()),
    ] {
        let mut relay = ready();
        assert!(relay.done(done(WireOutcome::Error(error))).is_ok());
    }
}
