//! The decision isolate against inline ES modules: named exports, the columnar
//! transport both ways and the purity shim. Shape errors are in `shape_tests`,
//! limits and termination in `limits_tests`; the helpers here serve both.

use oxy_surface_core::decision_seam::DecisionCallError;

use super::transport::{BatchBuilder, decode_columns};
use super::{DecisionIsolate, IsolateOpts, ReadCtx};

pub(super) fn open_with(src: &str, opts: IsolateOpts) -> DecisionIsolate {
    DecisionIsolate::spawn(src.to_string(), opts).expect("the isolate opens")
}

pub(super) fn open(src: &str) -> DecisionIsolate {
    open_with(
        src,
        IsolateOpts {
            seed: 7,
            heap_mb: 256,
            read_ctx: None,
        },
    )
}

pub(super) fn batch(t: f64, rows: usize, columns: &[(&str, &str, &[f64])]) -> (String, Vec<u8>) {
    let mut b = BatchBuilder::new(t, rows);
    for (group, field, values) in columns {
        b.column(group, field, values);
    }
    b.finish()
}

/// Call `export` and read one column of its answer.
pub(super) fn column(
    iso: &DecisionIsolate,
    export: &str,
    input: (String, Vec<u8>),
    at: (&str, &str),
) -> Vec<f64> {
    let (header, data) = iso
        .call(export, input.0, input.1)
        .expect("the call succeeds");
    let cols = decode_columns(&header, &data).expect("the answer decodes");
    cols.get(at.0, at.1).expect("the column is there").to_vec()
}

fn bits(v: &[f64]) -> Vec<u64> {
    v.iter().map(|x| x.to_bits()).collect()
}

#[test]
fn named_export_is_called() {
    let iso = open("export function a(b){return {action:{x:b.state.s.map(v=>v+1)}}}");
    let x = column(
        &iso,
        "a",
        batch(0.0, 3, &[("state", "s", &[1.0, 2.0, 3.0])]),
        ("action", "x"),
    );
    assert_eq!(x, vec![2.0, 3.0, 4.0]);
}

#[test]
fn columns_round_trip_bit_exact() {
    let values = [
        -0.0,
        0.0,
        1e-300,
        1e300,
        5e-324,
        f64::MIN_POSITIVE,
        f64::MAX,
        -1.5,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];
    let iso = open(
        "export function echo(b){return {out:{typed:b.state.v, plain:Array.from(b.state.v)}}}",
    );
    let input = batch(4.0, values.len(), &[("state", "v", &values)]);
    let (header, data) = iso.call("echo", input.0, input.1).expect("echo succeeds");
    let cols = decode_columns(&header, &data).expect("decodes");
    assert_eq!(bits(cols.get("out", "typed").unwrap()), bits(&values));
    assert_eq!(bits(cols.get("out", "plain").unwrap()), bits(&values));
}

#[test]
fn clock_throws() {
    let iso = open(
        r#"
        const CLOCK = "the clock is not available in a decision model";
        export function probe(b) {
            const out = [];
            for (const f of [
                () => Date.now(),
                () => new Date(),
                () => Date(),
                () => performance.now(),
            ]) {
                try { f(); out.push(0); }
                catch (e) { out.push(String(e && e.message).includes(CLOCK) ? 1 : 2); }
            }
            // A date from a number is not the clock, and still works.
            out.push(new Date(86400000).getTime() === 86400000 ? 1 : 0);
            return { probe: { x: out } };
        }
        "#,
    );
    let x = column(&iso, "probe", batch(0.0, 5, &[]), ("probe", "x"));
    assert_eq!(
        x,
        vec![1.0; 5],
        "each clock read throws the clock error: {x:?}"
    );
}

#[test]
fn policy_sees_no_ctx() {
    let iso = open_with(
        r#"
        export function policy(b, extra) {
            const seen = [
                arguments.length,
                typeof extra === "undefined" ? 0 : 1,
                typeof globalThis.ctx === "undefined" ? 0 : 1,
                typeof b.ctx === "undefined" ? 0 : 1,
                // No other deno_core op is reachable from the module.
                typeof Deno === "undefined" ? 0 : 1,
                typeof globalThis.__bootstrap === "undefined" ? 0 : 1,
            ];
            return { probe: { x: seen } };
        }
        "#,
        IsolateOpts {
            seed: 1,
            heap_mb: 256,
            // Even an isolate that has a read-only ctx for the loaders does not
            // hand it to a batched call.
            read_ctx: Some(ReadCtx::default()),
        },
    );
    let x = column(&iso, "policy", batch(0.0, 6, &[]), ("probe", "x"));
    assert_eq!(x, vec![1.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
}

const LOADER: &str = r#"
    export async function currentParameters(ctx, entities) {
        await Promise.resolve();
        return {
            ctx: ctx === undefined ? "none" : (Object.isFrozen(ctx) ? "frozen" : "open"),
            global: typeof globalThis.ctx,
            entities,
        };
    }
"#;

#[test]
fn decision_call_json_awaits_an_async_export() {
    let without = open(LOADER);
    let answer = without
        .call_json("currentParameters", r#"[["72HA-108"]]"#.to_string())
        .expect("the loader answers");
    let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(
        answer,
        serde_json::json!({"ctx": "none", "global": "undefined", "entities": ["72HA-108"]})
    );

    let with = open_with(
        LOADER,
        IsolateOpts {
            seed: 1,
            heap_mb: 256,
            read_ctx: Some(ReadCtx::default()),
        },
    );
    let answer = with
        .call_json("currentParameters", "[[]]".to_string())
        .expect("the loader answers");
    let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(answer["ctx"], "frozen", "a loader gets the read-only ctx");
    assert_eq!(answer["global"], "undefined", "and it is never a global");
}

/// A backtest asks its loaders as of the window's start with a last argument,
/// `{ asOf }`, which reaches the module as given; a module that ignores it answers as
/// before.
#[test]
fn decision_loaders_take_a_backtest_as_of() {
    let iso = open(
        r#"
        export function initialState(ctx, entities, opts) {
            return { entities, asOf: opts === undefined ? null : opts.asOf };
        }
        export function currentParameters(ctx) { return { values: {} }; }
        "#,
    );
    let answer = iso
        .call_json(
            "initialState",
            r#"[["A","B"],{"asOf":"2026-09-01T00:00:00Z"}]"#.to_string(),
        )
        .expect("the loader answers");
    let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(
        answer,
        serde_json::json!({ "entities": ["A", "B"], "asOf": "2026-09-01T00:00:00Z" })
    );
    let ignored = iso
        .call_json(
            "currentParameters",
            r#"[{"asOf":"2026-09-01T00:00:00Z"}]"#.to_string(),
        )
        .expect("a loader that ignores asOf still answers");
    assert_eq!(ignored, r#"{"values":{}}"#);
}

#[test]
fn decision_call_json_refuses_a_non_loader_export() {
    let iso = open_with(
        "export async function policy(ctx){ return { ctx: ctx === undefined ? 0 : 1 }; }",
        IsolateOpts {
            seed: 1,
            heap_mb: 256,
            read_ctx: Some(ReadCtx::default()),
        },
    );
    match iso.call_json("policy", "[]".to_string()) {
        Err(DecisionCallError::Shape { export, why }) => {
            assert_eq!(export, "policy");
            assert!(why.contains("initialState"), "names the loaders: {why}");
        }
        other => panic!("a policy must never be handed a ctx: {other:?}"),
    }
}

#[test]
fn isolate_survives_many_calls() {
    let iso = open("let n = 0; export function tick(b){ n += 1; return {out:{n:[n]}} }");
    let mut last = Vec::new();
    for _ in 0..1000 {
        last = column(&iso, "tick", batch(0.0, 1, &[]), ("out", "n"));
    }
    assert_eq!(
        last,
        vec![1000.0],
        "module state persisted across every call"
    );
}

#[test]
fn decision_json_answer_turns_typed_arrays_into_arrays() {
    let iso = open(
        "export function sampler(ctx, a){ const v = new Float64Array(a.n); v.fill(2.5); \
         return { paths: v, nested: [new Int32Array([1, 2])] }; }",
    );
    let answer = iso
        .call_json("sampler", r#"[{"n":3}]"#.to_string())
        .expect("the sampler answers");
    let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(
        answer,
        serde_json::json!({ "paths": [2.5, 2.5, 2.5], "nested": [[1, 2]] })
    );
}

/// The batch a policy gets from the engine's codec (`oxy-app`'s
/// `decision::codec`), packed with the same shared wire: every group, the
/// empty ones too, and the shape extras. The module reads each back.
#[test]
fn decision_shared_wire_round_trips_through_the_isolate() {
    let mut b = BatchBuilder::new(3.0, 2);
    b.shape("candidates", serde_json::json!(1))
        .shape("scenarios", serde_json::json!(1))
        .shape("entities", serde_json::json!(2))
        .shape("historyLength", serde_json::json!(2))
        .shape("forecastSteps", serde_json::json!(0))
        .column("state", "fba_stock", &[40.0, 5.0])
        .column("history", "sold", &[1.0, 2.0, 3.0, 4.0])
        .column("known", "history", &[2.0, 1.0])
        .group("forecast")
        .group("attributes")
        .column("parameters", "ship_qty", &[150.0, 7.0])
        .group("action");
    let (header, data) = b.finish();
    let iso = open(
        "export function policy(b) {
           const fill = (v) => new Float64Array(b.shape.rows).fill(v);
           const empty = ['forecast', 'attributes', 'action']
             .filter((g) => typeof b[g] === 'object' && Object.keys(b[g]).length === 0).length;
           return { action: {
             ship: b.parameters.ship_qty,
             lastSold: [b.history.sold[1], b.history.sold[3]],
             known: b.known.history,
             stock: b.state.fba_stock,
             historyLength: fill(b.shape.historyLength),
             forecastSteps: fill(b.shape.forecastSteps),
             entities: fill(b.shape.entities),
             t: fill(b.t),
             emptyGroups: fill(empty),
           } };
         }",
    );
    let (header, data) = iso.call("policy", header, data).expect("the call succeeds");
    let cols = decode_columns(&header, &data).expect("the answer decodes");
    let at = |field: &str| cols.get("action", field).expect(field).to_vec();
    assert_eq!(at("ship"), vec![150.0, 7.0]);
    assert_eq!(at("lastSold"), vec![2.0, 4.0]);
    assert_eq!(at("known"), vec![2.0, 1.0]);
    assert_eq!(at("stock"), vec![40.0, 5.0]);
    assert_eq!(at("historyLength"), vec![2.0, 2.0]);
    assert_eq!(at("forecastSteps"), vec![0.0, 0.0]);
    assert_eq!(at("entities"), vec![2.0, 2.0]);
    assert_eq!(at("t"), vec![3.0, 3.0]);
    assert_eq!(at("emptyGroups"), vec![3.0, 3.0]);
}
