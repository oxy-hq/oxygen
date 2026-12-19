//! The wire's contract, stated as properties: every frame of every kind
//! survives encode and decode (through the slice decoder and the stream reader
//! both), and a frame that is oversized, truncated, misdirected, of an unknown
//! kind or malformed is refused, never half-read.

use proptest::collection::{btree_map, vec};
use proptest::prelude::*;

use super::*;

fn json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(Value::from),
        any::<u64>().prop_map(Value::from),
        any::<String>().prop_map(Value::String),
    ];
    leaf.prop_recursive(3, 32, 4, |inner| {
        prop_oneof![
            vec(inner.clone(), 0..4).prop_map(Value::Array),
            btree_map(any::<String>(), inner, 0..4)
                .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

fn strings() -> impl Strategy<Value = Vec<String>> {
    vec(any::<String>(), 0..3)
}

fn deployment() -> impl Strategy<Value = DeploymentValues> {
    (
        any::<Option<u64>>(),
        any::<Option<u32>>(),
        any::<Option<String>>(),
        // Quarters: exact in binary, so the JSON round trip is exact too.
        proptest::option::of((4u32..400).prop_map(|n| f64::from(n) / 4.0)),
        any::<Option<u64>>(),
        any::<Option<bool>>(),
    )
        .prop_map(
            |(timeout_secs, max_retries, user_agent, factor, floor, insecure)| DeploymentValues {
                timeout_secs,
                max_retries,
                user_agent,
                retry_backoff_factor: factor,
                cursor_lag_floor_secs: floor,
                tls_danger_accept_invalid_certs: insecure,
                ..DeploymentValues::default()
            },
        )
}

fn settings() -> impl Strategy<Value = RunSettings> {
    (
        any::<Option<String>>(),
        any::<Option<String>>(),
        any::<Option<String>>(),
        strings(),
        strings(),
        deployment(),
        any::<bool>(),
    )
        .prop_map(
            |(contract_policy, environment, zone, prefixes, hosts, deployment, dsn_provider)| {
                RunSettings {
                    contract_policy,
                    environment,
                    upload_zone_root: zone,
                    ambient_read_prefixes: prefixes,
                    egress_allow_hosts: hosts,
                    deployment,
                    dsn_provider,
                }
            },
        )
}

fn class() -> impl Strategy<Value = ErrorClass> {
    prop_oneof![
        Just(ErrorClass::State),
        Just(ErrorClass::Transient),
        Just(ErrorClass::Other),
    ]
}

/// A snapshot's schema: airway's `Schema` serialized, so never `null`. The
/// parent sends `None` for no schema (`parent.rs`), and `Option<Value>` reads a
/// `null` back as `None`, so `Some(Null)` is not a reply and would not round
/// trip; generating it failed `every_frame_round_trips` on any seed that drew it.
fn schema() -> impl Strategy<Value = Value> {
    json().prop_filter("a schema is never null", |v| !v.is_null())
}

fn reply() -> impl Strategy<Value = WireReply> {
    prop_oneof![
        (json(), proptest::option::of(schema()), any::<i64>()).prop_map(
            |(state, schema, version)| WireReply::Snapshot {
                state,
                schema,
                version
            }
        ),
        Just(WireReply::Ack),
        any::<String>().prop_map(|dsn| WireReply::Dsn(Dsn(dsn))),
        (class(), any::<String>())
            .prop_map(|(class, message)| WireReply::Error(WireCallError { class, message })),
    ]
}

fn counts() -> impl Strategy<Value = BTreeMap<String, u64>> {
    btree_map(any::<String>(), any::<u64>(), 0..4)
}

fn call() -> impl Strategy<Value = WireCall> {
    prop_oneof![
        Just(WireCall::StateLoad),
        (json(), json(), any::<i64>()).prop_map(|(state, schema, expected_version)| {
            WireCall::StateSave {
                state,
                schema,
                expected_version,
            }
        }),
        (any::<String>(), any::<String>(), any::<String>()).prop_map(
            |(load_id, pipeline_name, schema_hash)| WireCall::LoadStarted {
                load_id,
                pipeline_name,
                schema_hash
            }
        ),
        (any::<String>(), counts()).prop_map(|(load_id, table_counts)| {
            WireCall::LoadCompleted {
                load_id,
                table_counts,
            }
        }),
        (any::<String>(), counts()).prop_map(|(load_id, table_counts)| WireCall::LoadPartial {
            load_id,
            table_counts
        }),
        (any::<String>(), any::<String>())
            .prop_map(|(load_id, error)| WireCall::LoadFailed { load_id, error }),
        Just(WireCall::DestinationDsn),
    ]
}

fn to_runner() -> impl Strategy<Value = Frame> {
    let start = (
        any::<u32>(),
        json(),
        btree_map(any::<String>(), any::<String>(), 0..4),
        settings(),
    )
        .prop_map(|(protocol, spec, secrets, settings)| {
            Frame::Start(Start {
                protocol,
                spec,
                secrets: Secrets(secrets),
                settings,
            })
        });
    prop_oneof![
        start,
        (any::<u32>(), reply()).prop_map(|(id, reply)| Frame::Reply { id, reply }),
        Just(Frame::Cancel),
    ]
}

fn to_parent() -> impl Strategy<Value = Frame> {
    let level = prop_oneof![
        Just(LogLevel::Info),
        Just(LogLevel::Warn),
        Just(LogLevel::Error)
    ];
    let outcome = prop_oneof![
        json().prop_map(|load_info| WireOutcome::Loaded { load_info }),
        any::<String>().prop_map(|error| WireOutcome::Failed { error }),
    ];
    prop_oneof![
        (any::<u32>(), call()).prop_map(|(id, call)| Frame::Call { id, call }),
        json().prop_map(|event| Frame::Event(WireEvent { event })),
        (level, any::<String>())
            .prop_map(|(level, message)| Frame::Log(WireLog { level, message })),
        outcome.prop_map(|outcome| Frame::Done(Done { outcome })),
    ]
}

fn frame() -> impl Strategy<Value = (Direction, Frame)> {
    prop_oneof![
        to_runner().prop_map(|f| (Direction::ToRunner, f)),
        to_parent().prop_map(|f| (Direction::ToParent, f)),
    ]
}

fn other(direction: Direction) -> Direction {
    match direction {
        Direction::ToRunner => Direction::ToParent,
        Direction::ToParent => Direction::ToRunner,
    }
}

/// Every frame `bytes` holds, read from a stream until its clean end.
fn read_all(direction: Direction, bytes: &[u8]) -> Result<Vec<Frame>, WireError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime");
    runtime.block_on(async {
        let mut reader = bytes;
        let mut frames = Vec::new();
        while let Some(frame) = read_frame(&mut reader, direction).await? {
            frames.push(frame);
        }
        Ok(frames)
    })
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
        prop_assert_eq!(read_all(direction, &bytes), Ok(vec![frame]));
    }

    /// Two frames back to back are read as two, in order: the reader takes
    /// exactly its frame's bytes.
    #[test]
    fn a_stream_of_frames_reads_in_order(
        a in to_parent(),
        b in to_parent(),
    ) {
        let mut bytes = a.encode().expect("encodes");
        bytes.extend(b.encode().expect("encodes"));
        prop_assert_eq!(read_all(Direction::ToParent, &bytes), Ok(vec![a, b]));
    }

    #[test]
    fn a_truncated_frame_is_refused(
        (direction, frame) in frame(),
        cut in any::<prop::sample::Index>(),
    ) {
        let bytes = frame.encode().expect("encodes");
        // Anywhere from one byte to one short of the whole frame.
        let cut = 1 + cut.index(bytes.len() - 1);
        prop_assert_eq!(decode(direction, &bytes[..cut]), Err(WireError::Truncated));
        prop_assert_eq!(read_all(direction, &bytes[..cut]), Err(WireError::Truncated));
    }

    #[test]
    fn trailing_bytes_are_refused((direction, frame) in frame(), extra in 1usize..8) {
        let mut bytes = frame.encode().expect("encodes");
        bytes.extend(std::iter::repeat_n(0u8, extra));
        prop_assert_eq!(decode(direction, &bytes), Err(WireError::TrailingBytes));
    }

    /// A frame that travels the other way is refused, so a runner can never
    /// send a `Start` or a `Reply`, and the parent never a `Call` or `Done`.
    #[test]
    fn a_misdirected_frame_is_refused((direction, frame) in frame()) {
        let bytes = frame.encode().expect("encodes");
        let kind = frame.kind() as u8;
        prop_assert_eq!(decode(other(direction), &bytes), Err(WireError::WrongDirection(kind)));
    }

    /// The cap is read from the header alone, before a byte of payload.
    #[test]
    fn an_oversized_length_is_refused_from_the_header(over in 1u32..1024, to_parent in any::<bool>()) {
        let (direction, kind) = match to_parent {
            true => (Direction::ToParent, Kind::Event),
            false => (Direction::ToRunner, Kind::Start),
        };
        let max = direction.max_frame();
        let bytes = header(max + over, kind as u8, 0);
        prop_assert_eq!(
            decode(direction, &bytes),
            Err(WireError::Oversized { len: max + over, max })
        );
        prop_assert_eq!(
            read_all(direction, &bytes),
            Err(WireError::Oversized { len: max + over, max })
        );
    }

    #[test]
    fn an_unknown_kind_is_refused(byte in any::<u8>(), id in any::<u32>(), to_parent in any::<bool>()) {
        prop_assume!(Kind::ALL.iter().all(|kind| *kind as u8 != byte));
        let direction = if to_parent { Direction::ToParent } else { Direction::ToRunner };
        let bytes = header(LENGTH_OVERHEAD, byte, id);
        prop_assert_eq!(decode(direction, &bytes), Err(WireError::UnknownKind(byte)));
        prop_assert_eq!(read_all(direction, &bytes), Err(WireError::UnknownKind(byte)));
    }

    #[test]
    fn a_call_id_on_a_frame_that_takes_none_is_refused(id in 1u32..=u32::MAX, to_parent in any::<bool>()) {
        let (direction, frame) = match to_parent {
            true => (Direction::ToParent, Frame::Done(Done::failed("x"))),
            false => (Direction::ToRunner, Frame::Cancel),
        };
        let mut bytes = frame.encode().expect("encodes");
        bytes[5..HEADER_LEN].copy_from_slice(&id.to_be_bytes());
        let kind = frame.kind() as u8;
        prop_assert_eq!(decode(direction, &bytes), Err(WireError::StrayCallId { kind, id }));
    }

    #[test]
    fn a_length_under_the_header_is_refused(len in 0u32..LENGTH_OVERHEAD) {
        let bytes = header(len, Kind::Done as u8, 0);
        prop_assert_eq!(decode(Direction::ToParent, &bytes), Err(WireError::TooShort(len)));
    }
}

#[test]
fn a_clean_end_between_frames_is_not_an_error() {
    assert_eq!(read_all(Direction::ToParent, &[]), Ok(Vec::new()));
}

/// A payload with a field its struct does not have is refused, not ignored.
#[test]
fn an_unknown_field_is_refused() {
    let payload = br#"{"outcome":{"failed":{"error":"x"}},"extra":1}"#;
    let mut bytes = header(LENGTH_OVERHEAD + payload.len() as u32, Kind::Done as u8, 0);
    bytes.extend_from_slice(payload);
    assert!(matches!(
        decode(Direction::ToParent, &bytes),
        Err(WireError::Malformed(_))
    ));
}

/// A call the parent does not know is refused, not answered.
#[test]
fn an_unknown_call_is_refused() {
    let payload = br#""read_the_database_url""#;
    let mut bytes = header(LENGTH_OVERHEAD + payload.len() as u32, Kind::Call as u8, 1);
    bytes.extend_from_slice(payload);
    assert!(matches!(
        decode(Direction::ToParent, &bytes),
        Err(WireError::Malformed(_))
    ));
}

#[test]
fn a_cancel_with_a_payload_is_refused() {
    let mut bytes = header(LENGTH_OVERHEAD + 2, Kind::Cancel as u8, 0);
    bytes.extend_from_slice(b"{}");
    assert!(matches!(
        decode(Direction::ToRunner, &bytes),
        Err(WireError::Malformed(_))
    ));
}

/// A frame over the reading side's cap is refused when it is encoded, so a
/// sender learns it at once rather than from the reader.
#[test]
fn encoding_refuses_a_frame_over_the_cap() {
    let frame = Frame::Log(WireLog {
        level: LogLevel::Info,
        message: "x".repeat(64),
    });
    let encoded = frame.encode().expect("under the real cap");
    let len = u32::try_from(encoded.len() - HEADER_LEN + LENGTH_OVERHEAD as usize).expect("small");
    assert_eq!(
        frame.encode_capped(len - 1),
        Err(WireError::Oversized { len, max: len - 1 })
    );
    assert_eq!(frame.encode_capped(len), Ok(encoded));
}

/// `Debug` never prints a secret's value or a DSN.
#[test]
fn debug_keeps_credentials_out() {
    let start = Start {
        protocol: PROTOCOL_VERSION,
        spec: serde_json::json!({"source": {"config": {"password": "hunter22"}}}),
        secrets: Secrets(BTreeMap::from([("pg".to_string(), "hunter22".to_string())])),
        settings: RunSettings::default(),
    };
    let printed = format!(
        "{start:?} {:?}",
        WireReply::Dsn(Dsn("postgres://u:hunter22@h".into()))
    );
    assert!(!printed.contains("hunter22"), "{printed}");
    assert!(printed.contains("\"pg\""), "names the secret: {printed}");
}
