//! The wire's contract, stated as properties: every frame of every kind
//! survives encode and decode (through the slice decoder and the stream reader
//! both), and a frame that is oversized, truncated or malformed is refused,
//! never half-read.

use proptest::collection::{btree_map, vec};
use proptest::prelude::*;
use tokio::sync::oneshot;

use super::super::super::test_calls::sample;
use super::super::convert::{AREAS, FAMILIES, family_name, family_of};
use super::*;
use oxy_custom_apps_runtime::env_policy::Family;
use oxy_custom_apps_runtime::env_policy::HostOp;

fn json() -> impl Strategy<Value = serde_json::Value> {
    let leaf = prop_oneof![
        Just(serde_json::Value::Null),
        any::<bool>().prop_map(serde_json::Value::Bool),
        any::<i64>().prop_map(serde_json::Value::from),
        any::<u64>().prop_map(serde_json::Value::from),
        any::<String>().prop_map(serde_json::Value::String),
    ];
    leaf.prop_recursive(3, 32, 4, |inner| {
        prop_oneof![
            vec(inner.clone(), 0..4).prop_map(serde_json::Value::Array),
            btree_map(any::<String>(), inner, 0..4)
                .prop_map(|m| serde_json::Value::Object(m.into_iter().collect())),
        ]
    })
}

fn bytes() -> impl Strategy<Value = Vec<u8>> {
    vec(any::<u8>(), 0..512)
}

fn host_error_kind() -> impl Strategy<Value = WireHostErrorKind> {
    prop_oneof![
        prop::sample::select(AREAS.map(|(_, name)| name).to_vec())
            .prop_map(|name| WireHostErrorKind::CapabilityMissing(name.to_string())),
        Just(WireHostErrorKind::Held),
        Just(WireHostErrorKind::Refused),
        Just(WireHostErrorKind::Backend),
        Just(WireHostErrorKind::Threw),
        Just(WireHostErrorKind::Internal),
        Just(WireHostErrorKind::MemoryLimit),
    ]
}

fn reply() -> impl Strategy<Value = WireReply> {
    prop_oneof![
        json().prop_map(WireReply::Value),
        (host_error_kind(), any::<String>())
            .prop_map(|(kind, message)| WireReply::Error(WireHostError { kind, message })),
        Just(WireReply::Dropped),
    ]
}

fn runtime_error() -> impl Strategy<Value = WireRuntimeError> {
    prop_oneof![
        any::<String>().prop_map(WireRuntimeError::Js),
        Just(WireRuntimeError::Cancelled),
        Just(WireRuntimeError::Timeout),
        Just(WireRuntimeError::OutOfMemory),
        any::<u64>().prop_map(WireRuntimeError::CpuLimit),
        Just(WireRuntimeError::Overloaded),
        any::<String>().prop_map(WireRuntimeError::Internal),
    ]
}

fn done() -> impl Strategy<Value = Done> {
    let response = (any::<u16>(), any::<String>(), any::<bool>(), any::<bool>()).prop_map(
        |(status, body, read_clock, read_random)| WireOutcome::Response {
            status,
            body,
            read_clock,
            read_random,
        },
    );
    let outcome = prop_oneof![response, runtime_error().prop_map(WireOutcome::Error)];
    (outcome, any::<Option<u32>>()).prop_map(|(outcome, init_ms)| Done { outcome, init_ms })
}

fn to_child() -> impl Strategy<Value = Frame> {
    let start = (
        any::<String>(),
        any::<String>(),
        btree_map(any::<String>(), any::<String>(), 0..4),
        any::<Option<u64>>(),
    )
        .prop_map(|(ctx, method, headers, heap_limit_bytes)| {
            Frame::Start(Start {
                ctx,
                method,
                headers,
                limits: Limits {
                    heap_limit_bytes,
                    timeout_ms: 30_000,
                },
            })
        });
    prop_oneof![
        start,
        bytes().prop_map(Frame::Artifact),
        bytes().prop_map(Frame::Body),
        (any::<u32>(), reply()).prop_map(|(id, reply)| Frame::Reply { id, reply }),
        Just(Frame::Terminate),
    ]
}

fn to_parent() -> impl Strategy<Value = Frame> {
    let hello = (
        any::<u32>(),
        any::<u32>(),
        any::<bool>(),
        any::<Option<u32>>(),
        any::<Option<u32>>(),
    )
        .prop_map(|(protocol, pid, seccomp, landlock_abi, uid)| {
            Frame::Hello(Hello {
                protocol,
                pid,
                sandbox: SandboxReport {
                    seccomp,
                    landlock_abi,
                    uid,
                },
            })
        });
    let call = (
        any::<u32>(),
        any::<String>(),
        any::<Option<String>>(),
        json(),
    )
        .prop_map(|(id, family, op, payload)| Frame::Call {
            id,
            call: WireCall {
                family,
                op,
                payload,
            },
        });
    let log = (any::<String>(), any::<String>())
        .prop_map(|(level, message)| Frame::Log(WireLog { level, message }));
    prop_oneof![
        hello,
        Just(Frame::Ready),
        call,
        log,
        done().prop_map(Frame::Done),
    ]
}

/// Any frame, and the direction it travels.
fn frame() -> impl Strategy<Value = (Direction, Frame)> {
    prop_oneof![
        to_child().prop_map(|f| (Direction::ToChild, f)),
        to_parent().prop_map(|f| (Direction::ToParent, f)),
    ]
}

/// The stream reader over `bytes`.
fn read_all(direction: Direction, bytes: &[u8]) -> Result<Option<(Frame, usize)>, WireError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime");
    runtime.block_on(read_frame(&mut &bytes[..], direction))
}

fn header(len: u32, kind: u8, id: u32) -> Vec<u8> {
    let mut out = len.to_be_bytes().to_vec();
    out.push(kind);
    out.extend_from_slice(&id.to_be_bytes());
    out
}

proptest! {
    #[test]
    fn every_frame_round_trips((direction, frame) in frame()) {
        let bytes = frame.encode().expect("encodes");
        prop_assert_eq!(decode(direction, &bytes), Ok(frame.clone()));
        prop_assert_eq!(read_all(direction, &bytes), Ok(Some((frame, bytes.len()))));
    }

    #[test]
    fn a_truncated_frame_is_refused((direction, frame) in frame(), cut in any::<prop::sample::Index>()) {
        let bytes = frame.encode().expect("encodes");
        let short = &bytes[..cut.index(bytes.len())];
        prop_assert_eq!(decode(direction, short), Err(WireError::Truncated));
        let expected = match short.is_empty() {
            // A stream that ends between frames has ended, not broken.
            true => Ok(None),
            false => Err(WireError::Truncated),
        };
        prop_assert_eq!(read_all(direction, short), expected);
    }

    #[test]
    fn bytes_after_the_frame_are_refused((direction, frame) in frame(), extra in vec(any::<u8>(), 1..16)) {
        let mut bytes = frame.encode().expect("encodes");
        bytes.extend_from_slice(&extra);
        prop_assert_eq!(decode(direction, &bytes), Err(WireError::TrailingBytes));
    }

    /// Refused from the header alone: nothing follows it, so a reader that
    /// tried to read the payload would report `Truncated` instead.
    #[test]
    fn an_oversized_frame_is_refused_before_its_payload(
        direction in prop_oneof![Just(Direction::ToChild), Just(Direction::ToParent)],
        over in 1..=u32::MAX - MAX_FRAME_FROM_PARENT,
    ) {
        let max = direction.max_frame();
        let len = max.saturating_add(over);
        let kind = Kind::ALL.into_iter().find(|k| k.direction() == direction).expect("a kind");
        let bytes = header(len, kind as u8, 0);
        prop_assert_eq!(decode(direction, &bytes), Err(WireError::Oversized { len, max }));
        prop_assert_eq!(read_all(direction, &bytes), Err(WireError::Oversized { len, max }));
    }

    #[test]
    fn a_length_under_the_header_is_refused(len in 0..LENGTH_OVERHEAD) {
        let bytes = header(len, Kind::Ready as u8, 0);
        prop_assert_eq!(read_all(Direction::ToParent, &bytes), Err(WireError::TooShort(len)));
    }

    #[test]
    fn an_unknown_kind_is_refused(kind in any::<u8>(), id in any::<u32>()) {
        prop_assume!(Kind::ALL.iter().all(|k| *k as u8 != kind));
        let bytes = header(LENGTH_OVERHEAD, kind, id);
        prop_assert_eq!(decode(Direction::ToParent, &bytes), Err(WireError::UnknownKind(kind)));
        prop_assert_eq!(decode(Direction::ToChild, &bytes), Err(WireError::UnknownKind(kind)));
    }

    /// A child cannot send what only a parent sends, nor the other way round.
    #[test]
    fn a_frame_sent_the_wrong_way_is_refused((direction, frame) in frame()) {
        let bytes = frame.encode().expect("encodes");
        let other = match direction {
            Direction::ToChild => Direction::ToParent,
            Direction::ToParent => Direction::ToChild,
        };
        prop_assert_eq!(
            decode(other, &bytes),
            Err(WireError::WrongDirection(frame.kind() as u8))
        );
    }

    #[test]
    fn a_call_id_on_a_frame_that_takes_none_is_refused(id in 1..=u32::MAX) {
        let bytes = header(LENGTH_OVERHEAD, Kind::Ready as u8, id);
        prop_assert_eq!(
            decode(Direction::ToParent, &bytes),
            Err(WireError::StrayCallId { kind: Kind::Ready as u8, id })
        );
    }

    /// Arbitrary bytes where a control frame's JSON goes are refused, or —
    /// when they happen to parse — make a frame that itself round-trips.
    #[test]
    fn a_malformed_payload_is_refused_or_round_trips(
        kind in prop::sample::select(vec![Kind::Hello, Kind::Call, Kind::Log, Kind::Done]),
        payload in bytes(),
    ) {
        let mut bytes = header(LENGTH_OVERHEAD + payload.len() as u32, kind as u8, 0);
        bytes.extend_from_slice(&payload);
        match decode(Direction::ToParent, &bytes) {
            Err(error) => prop_assert!(matches!(error, WireError::Malformed(_)), "{error}"),
            Ok(frame) => {
                let again = frame.encode().expect("encodes");
                prop_assert_eq!(decode(Direction::ToParent, &again), Ok(frame));
            }
        }
    }

    #[test]
    fn a_host_error_round_trips(kind in host_error_kind(), message in any::<String>()) {
        let wire = WireHostError { kind, message };
        let error = wire.clone().into_host_error().expect("a known kind");
        prop_assert_eq!(WireHostError::of(&error), wire);
    }

    #[test]
    fn a_runtime_error_round_trips(error in runtime_error()) {
        prop_assert_eq!(WireRuntimeError::of(&error.clone().into_runtime_error()), error);
    }

    #[test]
    fn a_result_round_trips(done in done()) {
        let init_ms = done.init_ms;
        prop_assert_eq!(Done::of(done.clone().into_result(), init_ms), done);
    }

    /// A `Call` frame names a `HostCall`, or is refused; it never names one
    /// that would describe itself differently.
    #[test]
    fn a_call_frame_is_refused_or_names_itself(
        family in prop_oneof![
            prop::sample::select(FAMILIES.map(|(_, name)| name.to_string()).to_vec()),
            any::<String>(),
        ],
        op in prop_oneof![
            Just(None),
            prop::sample::select(vec!["query", "people", "send", "facts", "run", "nope"])
                .prop_map(|op| Some(op.to_string())),
            any::<Option<String>>(),
        ],
        payload in json(),
    ) {
        let call = WireCall { family, op, payload };
        let (reply, _rx) = oneshot::channel();
        if let Ok(host_call) = call.clone().into_host_call(reply) {
            prop_assert_eq!(WireCall::from_host_call(host_call).0, call);
        }
    }
}

/// Every call the isolate can make crosses as itself: the broker on the
/// other side names it by the same registry op.
#[test]
fn every_registry_op_crosses_as_itself() {
    for op in HostOp::ALL {
        let (wire, _reply) = WireCall::from_host_call(sample(*op));
        let bytes = Frame::Call {
            id: 7,
            call: wire.clone(),
        }
        .encode()
        .expect("encodes");
        let Ok(Frame::Call { id: 7, call }) = decode(Direction::ToParent, &bytes) else {
            panic!("{op:?} did not decode as a call");
        };
        let (reply, _rx) = oneshot::channel();
        let crossed = call
            .into_host_call(reply)
            .expect("a call the isolate sends");
        assert_eq!(crossed.op(), Some(*op), "{op:?}");
        assert_eq!(WireCall::from_host_call(crossed).0, wire, "{op:?}");
    }
}

/// The wire's own family table covers the registry, one name each.
#[test]
fn every_family_has_one_wire_name() {
    for family in Family::ALL {
        let name = family_name(*family);
        assert!(!name.is_empty(), "{family:?} has no wire name");
        assert_eq!(family_of(name), Some(*family));
    }
    let mut names: Vec<_> = FAMILIES.iter().map(|(_, n)| *n).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), FAMILIES.len());
}

/// What the isolate could never have sent is refused, not reinterpreted.
#[test]
fn a_call_its_family_cannot_take_is_refused() {
    let refused = |family: &str, op: Option<&str>, payload: serde_json::Value| {
        let call = WireCall {
            family: family.into(),
            op: op.map(str::to_string),
            payload,
        };
        let (reply, _rx) = oneshot::channel();
        matches!(call.into_host_call(reply), Err(WireError::Malformed(_)))
    };
    let sql = serde_json::json!("select 1");
    assert!(
        refused("filesystem", None, sql.clone()),
        "a family off the table"
    );
    assert!(
        refused("query", Some("drop"), sql.clone()),
        "a sub-op on a bare family"
    );
    assert!(
        refused("semantic", Some("write"), serde_json::json!({})),
        "the wrong fixed sub-op"
    );
    assert!(
        refused("storage", None, serde_json::json!({})),
        "no sub-op where one is named"
    );
    assert!(
        refused("query", None, serde_json::json!({ "sql": "x" })),
        "sql that is not a string"
    );
    assert!(
        refused("org", Some("people"), sql),
        "ctx.org with arguments"
    );
    let positional = serde_json::json!(["https://x", {}]);
    assert!(
        refused("fetch", None, positional),
        "arguments given by position"
    );
    let extra = serde_json::json!({ "url": "https://x", "init": {}, "org": "other" });
    assert!(
        refused("fetch", None, extra),
        "an argument the op does not take"
    );
    // A sub-op the family takes but the registry lacks crosses: the broker
    // refuses it as unknown, in the words it uses today.
    assert!(!refused("storage", Some("rename"), serde_json::json!({})));
}

/// A frame's struct takes no field it does not name, and a frame with no
/// payload takes none.
#[test]
fn a_payload_with_more_than_its_kind_is_refused() {
    let hello = br#"{"protocol":1,"pid":2,"sandbox":{"seccomp":false,"landlock_abi":null,"uid":null},"org":"x"}"#;
    let mut bytes = header(LENGTH_OVERHEAD + hello.len() as u32, Kind::Hello as u8, 0);
    bytes.extend_from_slice(hello);
    assert!(matches!(
        decode(Direction::ToParent, &bytes),
        Err(WireError::Malformed(_))
    ));
    let mut ready = header(LENGTH_OVERHEAD + 1, Kind::Ready as u8, 0);
    ready.push(0);
    assert!(matches!(
        decode(Direction::ToParent, &ready),
        Err(WireError::Malformed(_))
    ));
}

/// A sender cannot build a frame its reader would refuse for size.
#[test]
fn a_frame_over_the_readers_cap_is_not_encoded() {
    let log = Frame::Log(WireLog {
        level: "info".into(),
        message: "x".repeat(MAX_FRAME_FROM_CHILD as usize),
    });
    assert!(matches!(log.encode(), Err(WireError::Oversized { .. })));
}
