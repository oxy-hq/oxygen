//! World mode (Airdynamic §9.2): a batched call whose header carries `world` calls the
//! export with frames, a frozen `cx` and strings, and reads a frame back with typed
//! columns. And the decision batched call it sits beside, unchanged.

use oxy_decision_wire::typed::{TypedColumn, decode_typed};
use oxy_surface_core::decision_seam::DecisionCallError;
use serde_json::{Value, json};

use super::DecisionIsolate;
use super::tests::{batch, open};
use super::transport::{AnswerHeader, BatchBuilder, decode_columns};

/// The `rows` frame every test sends: three rows of a store, a step and a measure.
fn rows_batch(world: Value) -> (String, Vec<u8>) {
    let mut b = BatchBuilder::new(0.0, 3);
    b.column("rows", "units", &[1.0, 2.0, 3.0])
        .typed_dict("rows", "store", &[Some("a"), Some("b"), Some("a")])
        .typed_i32("rows", "t", &[10, 11, 12]);
    let (header, data) = b.finish();
    let mut header: Value = serde_json::from_str(&header).expect("the header is JSON");
    header["world"] = world;
    (header.to_string(), data)
}

fn cx() -> Value {
    json!({ "params": { "min_hours": 4 }, "seed": 9, "stage": "backfill", "settledThrough": 100 })
}

fn observe_call(args: Value) -> (String, Vec<u8>) {
    rows_batch(json!({ "cx": cx(), "args": args }))
}

/// The answer's typed columns (group `out`) and its `f64` ones.
fn answer(
    iso: &DecisionIsolate,
    export: &str,
    input: (String, Vec<u8>),
) -> (
    std::collections::BTreeMap<String, TypedColumn>,
    std::collections::BTreeMap<String, Vec<f64>>,
) {
    let (header, data) = iso
        .call(export, input.0, input.1)
        .expect("the call answers");
    let parsed: AnswerHeader = serde_json::from_str(&header).expect("the answer header");
    let mut typed = decode_typed(&parsed.typed, &data).expect("typed columns decode");
    let f64s = decode_columns(&header, &data)
        .expect("f64 columns decode")
        .into_groups();
    (
        typed.remove("out").unwrap_or_default(),
        f64s.get("out").cloned().unwrap_or_default(),
    )
}

fn shape_error(iso: &DecisionIsolate, export: &str, input: (String, Vec<u8>)) -> String {
    match iso.call(export, input.0, input.1) {
        Err(DecisionCallError::Shape { why, .. }) => why,
        other => panic!("expected a shape error, got {other:?}"),
    }
}

/// A dictionary column's rows as owned strings (`None` for a null).
fn dict(c: &TypedColumn) -> Vec<Option<String>> {
    match c {
        TypedColumn::Dict(d) => d.to_strings(),
        other => panic!("not a dictionary column: {other:?}"),
    }
}

fn strings(v: &[&str]) -> Vec<Option<String>> {
    v.iter().map(|s| Some(s.to_string())).collect()
}

#[test]
fn world_observe_reads_typed_frames() {
    let iso = open(
        r#"
        export function observe(rows, cx) {
            const n = rows.length;
            return {
                length: n,
                series: rows.store,
                t: rows.t,
                target: Array.from({ length: n }, () => "units"),
                lo: rows.units,
                hi: new Float64Array(n).fill(Infinity),
                kind: Uint8Array.of(0, 1, 6),
            };
        }
        "#,
    );
    let (typed, f64s) = answer(
        &iso,
        "observe",
        observe_call(json!([{ "frame": "rows" }, { "cx": true }])),
    );
    let mut keys: Vec<&str> = typed
        .keys()
        .chain(f64s.keys())
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(keys, ["hi", "kind", "lo", "series", "t", "target"]);
    assert_eq!(dict(&typed["series"]), strings(&["a", "b", "a"]));
    assert_eq!(typed["t"], TypedColumn::I32(vec![10, 11, 12]));
    assert_eq!(dict(&typed["target"]), strings(&["units"; 3]));
    assert_eq!(typed["kind"], TypedColumn::U8(vec![0, 1, 6]));
    assert_eq!(f64s["lo"], [1.0, 2.0, 3.0]);
    assert_eq!(f64s["hi"], [f64::INFINITY; 3]);
}

#[test]
fn world_mode_passes_cx() {
    let iso = open(
        r#"
        export function observe(rows, cx) {
            let mutated = 1;
            try { cx.params.min_hours = 99; } catch { mutated = 0; }
            const frozen = Object.isFrozen(cx) && Object.isFrozen(cx.params) ? 1 : 0;
            return {
                length: rows.length,
                lo: Float64Array.of(cx.params.min_hours, cx.settledThrough, cx.seed),
                hi: Float64Array.of(frozen, mutated, Object.keys(cx).length),
                stage: [cx.stage, null, typeof rows.random],
            };
        }
        "#,
    );
    let (typed, f64s) = answer(
        &iso,
        "observe",
        observe_call(json!([{ "frame": "rows" }, { "cx": true }])),
    );
    assert_eq!(f64s["lo"], [4.0, 100.0, 9.0]);
    assert_eq!(f64s["hi"], [1.0, 0.0, 4.0], "cx is frozen, four keys");
    assert_eq!(
        dict(&typed["stage"]),
        [Some("backfill".into()), None, Some("undefined".into())],
        "a null string is code -1; a frame has no batch.random"
    );
}

#[test]
fn world_args_follow_the_header_order() {
    let iso = open(
        r#"
        export function ingest(producer, rows, cx) {
            let random = "drew";
            try { Math.random(); } catch { random = "refused"; }
            return {
                length: rows.length,
                producer: [producer, cx.stage, random],
            };
        }
        "#,
    );
    let (typed, _) = answer(
        &iso,
        "ingest",
        observe_call(json!([{ "string": "p1" }, { "frame": "rows" }, { "cx": true }])),
    );
    assert_eq!(
        dict(&typed["producer"]),
        strings(&["p1", "backfill", "refused"])
    );
}

#[test]
fn world_missing_export_is_named() {
    let iso = open("export function observe(rows) { return { length: rows.length }; }");
    let why = shape_error(&iso, "derive", observe_call(json!([{ "frame": "rows" }])));
    assert!(why.starts_with("missing export"), "{why}");
    assert!(why.contains("derive"), "{why}");
}

#[test]
fn world_answer_with_plain_array_is_a_shape_error() {
    let iso = open("export function observe(rows) { return { length: 3, lo: [1, 2, 3] }; }");
    let why = shape_error(&iso, "observe", observe_call(json!([{ "frame": "rows" }])));
    assert!(why.contains("lo"), "names the column: {why}");
}

#[test]
fn world_answer_column_types_and_length_are_checked() {
    let iso = open(
        r#"
        export function short(rows) { return { length: 3, lo: Float64Array.of(1) }; }
        export function float32(rows) { return { length: 3, lo: new Float32Array(3) }; }
        export function nolength(rows) { return { lo: new Float64Array(3) }; }
        export function proto(rows) {
            const f = { length: 3 };
            Object.defineProperty(f, "__proto__", { value: new Float64Array(3), enumerable: true });
            return f;
        }
        "#,
    );
    for (export, needle) in [
        ("short", "lo"),
        ("float32", "lo"),
        ("nolength", "length"),
        ("proto", "__proto__"),
    ] {
        let why = shape_error(&iso, export, observe_call(json!([{ "frame": "rows" }])));
        assert!(why.contains(needle), "{export}: {why}");
    }
}

#[test]
fn world_aux_may_differ_in_length() {
    let mut b = BatchBuilder::new(0.0, 3);
    b.column("rows", "units", &[1.0, 2.0, 3.0])
        .typed_i32("rows", "t", &[10, 11, 12])
        .column("aux", "hours", &[7.5, 8.0])
        .typed_dict("aux", "store", &[Some("a"), None]);
    let (header, data) = b.finish();
    let mut header: Value = serde_json::from_str(&header).unwrap();
    header["world"] = json!({
        "cx": cx(),
        "args": [{ "frame": "rows" }, { "cx": true }, { "frame": "aux" }]
    });
    let iso = open(
        r#"
        export function observe(rows, cx, aux) {
            return {
                length: rows.length,
                n: Float64Array.of(rows.length, aux.length, aux.hours[1]),
                store: [aux.store[0], aux.store[1], null],
            };
        }
        "#,
    );
    let (typed, f64s) = answer(&iso, "observe", (header.to_string(), data));
    assert_eq!(f64s["n"], [3.0, 2.0, 8.0]);
    assert_eq!(dict(&typed["store"]), [Some("a".into()), None, None]);
}

#[test]
fn world_answer_length_is_free() {
    let iso = open(
        r#"
        export function observe(rows) {
            const n = rows.length * 2;
            return {
                length: n,
                lo: new Float64Array(n).fill(1),
                kind: new Uint8Array(n),
                series: Array.from({ length: n }, (_, i) => rows.store[i % rows.length]),
            };
        }
        "#,
    );
    let (typed, f64s) = answer(&iso, "observe", observe_call(json!([{ "frame": "rows" }])));
    assert_eq!(f64s["lo"], [1.0; 6]);
    assert_eq!(typed["kind"], TypedColumn::U8(vec![0; 6]));
    assert_eq!(
        dict(&typed["series"]),
        strings(&["a", "b", "a", "a", "b", "a"])
    );
}

#[test]
fn world_answer_with_unequal_columns_is_a_shape_error() {
    let iso = open(
        "export function observe(rows) { return { length: 3, lo: new Float64Array(3), hi: new Float64Array(2) }; }",
    );
    let why = shape_error(&iso, "observe", observe_call(json!([{ "frame": "rows" }])));
    assert!(why.contains("hi") && why.contains('2'), "{why}");
}

#[test]
fn world_answer_over_the_row_cap_is_refused() {
    // No columns, so the cap is reached without allocating 4M rows.
    let iso = open(&format!(
        "export function observe(rows) {{ return {{ length: {} }}; }}",
        super::world_transport::WORLD_MAX_ANSWER_ROWS + 1
    ));
    let why = shape_error(&iso, "observe", observe_call(json!([{ "frame": "rows" }])));
    assert!(why.contains("at most"), "{why}");
    let iso = open(&format!(
        "export function observe(rows) {{ return {{ length: {} }}; }}",
        super::world_transport::WORLD_MAX_ANSWER_ROWS
    ));
    assert!(
        iso.call(
            "observe",
            observe_call(json!([{ "frame": "rows" }])).0,
            observe_call(json!([{ "frame": "rows" }])).1
        )
        .is_ok()
    );
}

#[test]
fn world_answer_with_nan_is_refused() {
    let iso = open(
        "export function observe(rows) { return { length: 3, lo: Float64Array.of(1, NaN, 3) }; }",
    );
    let why = shape_error(&iso, "observe", observe_call(json!([{ "frame": "rows" }])));
    assert!(why.contains("NaN"), "{why}");
}

#[test]
fn world_call_naming_an_absent_frame_is_refused() {
    let iso = open("export function observe(rows) { return { length: 3 }; }");
    let why = shape_error(&iso, "observe", observe_call(json!([{ "frame": "aux" }])));
    assert!(why.contains("aux"), "{why}");
    let why = shape_error(&iso, "observe", observe_call(json!([{ "cx": false }])));
    assert!(why.contains("world"), "{why}");
}

/// A world frame's field may be a semantic member's dotted name, which the module reads by
/// that name, both ways.
#[test]
fn world_frame_accepts_a_dotted_member() {
    let iso = open(
        r#"
        export function observe(rows) {
            const n = rows.length;
            return { length: n, "sales.units": rows["sales.units"], series: rows.store, t: rows.t };
        }
        "#,
    );
    let mut b = BatchBuilder::new(0.0, 2);
    b.column("rows", "sales.units", &[4.0, 5.0])
        .typed_dict("rows", "store", &[Some("a"), Some("b")])
        .typed_i32("rows", "t", &[1, 2]);
    let (header, data) = b.finish();
    let mut header: Value = serde_json::from_str(&header).expect("the header is JSON");
    header["world"] = json!({ "cx": cx(), "args": [{ "frame": "rows" }, { "cx": true }] });
    let (_, f64s) = answer(&iso, "observe", (header.to_string(), data));
    assert_eq!(f64s["sales.units"], vec![4.0, 5.0]);
}

/// A member ending in `length` is a flat key on the frame; only the whole name `length` is
/// the frame's own.
#[test]
fn world_frame_accepts_a_member_ending_in_length() {
    let iso = open(
        r#"
        export function observe(rows) {
            return { length: rows.length, "trips.length": rows["trips.length"] };
        }
        "#,
    );
    let mut b = BatchBuilder::new(0.0, 2);
    b.column("rows", "trips.length", &[4.0, 5.0]);
    let (header, data) = b.finish();
    let mut header: Value = serde_json::from_str(&header).expect("the header is JSON");
    header["world"] = json!({ "cx": cx(), "args": [{ "frame": "rows" }, { "cx": true }] });
    let (_, f64s) = answer(&iso, "observe", (header.to_string(), data));
    assert_eq!(f64s["trips.length"], vec![4.0, 5.0]);
}

/// The whole name `length` is the frame's own, in the batch.
#[test]
fn world_frame_refuses_a_column_named_length() {
    let iso = open(r#"export function observe(rows) { return { length: 0 }; }"#);
    let mut b = BatchBuilder::new(0.0, 1);
    b.column("rows", "length", &[1.0]);
    let (header, data) = b.finish();
    let mut header: Value = serde_json::from_str(&header).expect("the header is JSON");
    header["world"] = json!({ "cx": cx(), "args": [{ "frame": "rows" }] });
    let why = shape_error(&iso, "observe", (header.to_string(), data));
    assert!(
        why.contains("not a column name") || why.contains("length"),
        "{why}"
    );
}

/// No segment of a dotted field may reach a prototype, in the batch or the answer.
#[test]
fn world_frame_refuses_a_proto_segment() {
    let iso = open(
        r#"export function observe(rows) { return { length: 0, "a.constructor": new Float64Array(0) }; }"#,
    );
    for bad in [
        "a.__proto__",
        "constructor",
        "a.prototype",
        "length",
        "a..b",
        ".a",
    ] {
        let mut b = BatchBuilder::new(0.0, 1);
        b.column("rows", bad, &[1.0]);
        let (header, data) = b.finish();
        let mut header: Value = serde_json::from_str(&header).expect("the header is JSON");
        header["world"] = json!({ "cx": cx(), "args": [{ "frame": "rows" }] });
        let why = shape_error(&iso, "observe", (header.to_string(), data));
        assert!(
            why.contains("not a column name") || why.contains("length"),
            "{bad}: {why}"
        );
    }
    let why = shape_error(&iso, "observe", observe_call(json!([{ "frame": "rows" }])));
    assert!(why.contains("not a column name"), "{why}");
}

/// A decision batched call answers the same header text and bytes it did before typed
/// columns and world mode existed.
#[test]
fn decision_batched_call_unchanged() {
    let iso = open("export function a(b){return {action:{x:b.state.s.map(v=>v*2)}}}");
    let input = batch(0.0, 3, &[("state", "s", &[1.0, 2.0, 3.0])]);
    let (header, data) = iso.call("a", input.0, input.1).expect("the call answers");
    assert_eq!(header, r#"{"columns":{"action":{"x":[0,3]}}}"#);
    let want: Vec<u8> = [2.0f64, 4.0, 6.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    assert_eq!(data, want);
}
