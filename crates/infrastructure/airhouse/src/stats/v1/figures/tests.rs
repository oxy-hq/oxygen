use super::*;
use proptest::prelude::*;
use serde_json::json;

fn read(v: Value) -> CostFigures {
    serde_json::from_value(v).expect("a figures object always parses")
}

#[test]
fn every_figure_present_is_read_as_sent() {
    let got = read(json!({
        "bytes_read": 702988, "read_requests": 3, "bytes_written": 0, "rows_scanned": 99999,
        "cpu_seconds": 0.010, "peak_memory_bytes": 5900000, "peak_temp_bytes": 0, "from_cache": true
    }));
    assert_eq!(got.bytes_read, Some(702_988));
    assert_eq!(got.read_requests, Some(3));
    assert_eq!(got.bytes_written, Some(0));
    assert_eq!(got.rows_scanned, Some(99_999));
    assert_eq!(got.cpu_seconds, Some(0.010));
    assert_eq!(got.peak_memory_bytes, Some(5_900_000));
    assert_eq!(got.peak_temp_bytes, Some(0));
    assert_eq!(got.from_cache, Some(true));
}

#[test]
fn an_engine_that_sends_none_gives_none_not_zero() {
    assert_eq!(read(json!({})), CostFigures::default());
    assert_eq!(read(json!({"bytes_read": null})).bytes_read, None);
}

#[test]
fn a_wrong_type_drops_that_figure_and_only_that_one() {
    let got = read(json!({
        "bytes_read": "12", "read_requests": 7, "rows_scanned": -4, "cpu_seconds": "fast",
        "peak_memory_bytes": 1.5, "peak_temp_bytes": [1], "from_cache": "yes", "bytes_written": {}
    }));
    assert_eq!(got.bytes_read, None);
    assert_eq!(got.read_requests, Some(7));
    assert_eq!(got.rows_scanned, None);
    assert_eq!(got.cpu_seconds, None);
    assert_eq!(got.peak_memory_bytes, None);
    assert_eq!(got.peak_temp_bytes, None);
    assert_eq!(got.from_cache, None);
    assert_eq!(got.bytes_written, None);
}

#[test]
fn a_whole_number_sent_as_a_float_is_still_that_number() {
    assert_eq!(read(json!({"bytes_read": 4096.0})).bytes_read, Some(4096));
}

#[test]
fn a_negative_cpu_time_is_absent_and_zero_is_zero() {
    assert_eq!(read(json!({"cpu_seconds": -0.5})).cpu_seconds, None);
    assert_eq!(read(json!({"cpu_seconds": 0})).cpu_seconds, Some(0.0));
}

#[test]
fn unknown_fields_are_ignored() {
    assert_eq!(
        read(json!({"bytes_read": 1, "added_later": {"x": 1}})).bytes_read,
        Some(1)
    );
}

#[test]
fn an_absent_figure_stays_absent_on_the_way_out() {
    let out = serde_json::to_value(read(json!({"read_requests": 2}))).unwrap();
    assert_eq!(out, json!({"read_requests": 2}));
}

#[test]
fn percent_is_only_a_number_from_0_to_100() {
    for (v, want) in [
        (json!(0), Some(0.0)),
        (json!(42.5), Some(42.5)),
        (json!(100), Some(100.0)),
        (json!(100.5), None),
        (json!(-0.1), None),
        (json!("50"), None),
        (json!(null), None),
        (json!(true), None),
    ] {
        assert_eq!(percent_of(&v), want, "{v}");
    }
}

fn any_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        any::<u64>().prop_map(Value::from),
        any::<f64>()
            .prop_map(|f| serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number)),
        ".{0,8}".prop_map(Value::from),
    ];
    leaf.prop_recursive(2, 8, 3, |inner| {
        prop_oneof![
            proptest::collection::vec(inner.clone(), 0..3).prop_map(Value::Array),
            proptest::collection::btree_map("[a-z]{1,4}", inner, 0..3)
                .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

const FIELDS: [&str; 8] = [
    "bytes_read",
    "read_requests",
    "bytes_written",
    "rows_scanned",
    "cpu_seconds",
    "peak_memory_bytes",
    "peak_temp_bytes",
    "from_cache",
];

proptest! {
    /// Any subset of the figures, each holding any JSON at all, parses, never
    /// panics, and a figure is only ever present when the field was a number (a
    /// bool for `from_cache`) that meets its contract: nothing is invented.
    #[test]
    fn any_subset_of_any_values_parses_and_invents_nothing(
        picks in proptest::collection::vec((0usize..8, any_json()), 0..10),
    ) {
        let mut obj = serde_json::Map::new();
        for (i, v) in &picks {
            obj.insert(FIELDS[*i].to_string(), v.clone());
        }
        let got: CostFigures = serde_json::from_value(Value::Object(obj.clone()))
            .expect("a figures object parses whatever its fields hold");
        let sent = |name: &str| obj.get(name);
        for (name, present) in [
            ("bytes_read", got.bytes_read.is_some()),
            ("read_requests", got.read_requests.is_some()),
            ("bytes_written", got.bytes_written.is_some()),
            ("rows_scanned", got.rows_scanned.is_some()),
            ("cpu_seconds", got.cpu_seconds.is_some()),
            ("peak_memory_bytes", got.peak_memory_bytes.is_some()),
            ("peak_temp_bytes", got.peak_temp_bytes.is_some()),
            ("from_cache", got.from_cache.is_some()),
        ] {
            if present {
                let v = sent(name).expect("a figure with no field was invented");
                prop_assert!(v.is_number() || v.is_boolean(), "{name} from {v}");
            }
        }
        if let Some(v) = got.bytes_read {
            prop_assert_eq!(count_of(sent("bytes_read").unwrap()), Some(v));
        }
        if let Some(c) = got.cpu_seconds {
            prop_assert!(c.is_finite() && c >= 0.0);
        }
    }
}

/// A running statement's progress goes through the percent reader, not the plain measure:
/// anything over 100 is dropped to unknown on the statement itself, the row stays.
#[test]
fn a_running_statements_progress_is_read_as_a_percent() {
    use super::super::pod::RunningStatement;
    let row = |progress: serde_json::Value| -> RunningStatement {
        serde_json::from_value(serde_json::json!({
            "query_id": "q1", "tenant": "acme", "state": "running",
            "elapsed_ms": 10, "progress_percent": progress,
        }))
        .expect("the row is never dropped for its progress")
    };
    assert_eq!(row(serde_json::json!(42.5)).progress_percent, Some(42.5));
    assert_eq!(row(serde_json::json!(100)).progress_percent, Some(100.0));
    assert_eq!(row(serde_json::json!(140)).progress_percent, None);
    assert_eq!(row(serde_json::json!(-1)).progress_percent, None);
    assert_eq!(row(serde_json::json!("half")).progress_percent, None);
}
