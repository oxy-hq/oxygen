//! [`HostModuleRunner`] over a real V8 isolate: each test stores a `world.js` fixture in the
//! build store (a temp `OXY_STATE_DIR`, as the isolate's own world-host tests do) and runs it
//! through the custom-apps world host, the one production `WorldModuleHost`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use oxy_airdynamic::batch::{EventId, SeriesKey, TargetId};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::control::ModuleBuild;
use oxy_airdynamic::ports::module::{
    ModuleCall, ObservedRows, WorldContext, WorldModuleRunner, WorldParams,
};
use oxy_airdynamic::ports::semantic::{Column, StageRows};
use oxy_airdynamic_wire::codes::CensorKind;
use oxy_airdynamic_wire::world::{WorldDef, parse_world};
use oxy_api_airdynamic::{HostModuleRunner, ModuleLimits, store_key};
use oxy_custom_apps_isolate::world::WorldHost;
use oxy_surface_core::airdynamic_seam::{OpenWorldModule, WORLD_MODULE_PATH, WorldModuleHost};
use oxy_surface_core::decision_seam::{DecisionHostError, OpenedModule};
use uuid::Uuid;

const WORLD: &str = r#"
name: toy
module: ./toy.world.ts
stages:
  - name: daily
    grain: { entity: stores.store, time: sales.day, step: day }
targets:
  - { name: units, stage: daily, actual: units, support: [0, .inf] }
producers:
  - { name: pusher, source: push, targets: [units] }
events:
  - { name: stockout, target: units, lead_time: 1d, foresight_threshold: 0.5 }
scoring:
  schedule: "0 5 * * *"
  observation_lag: 1d
  settle_after: 2d
  horizons: [1]
  coverage: [0.8]
"#;

pub(super) const LIMITS: ModuleLimits = ModuleLimits {
    heap_mb: 64,
    call_secs: 30,
};

/// The build store in a temp dir of this test's own (nextest runs each test in a process).
pub(super) fn store_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    // SAFETY: set before any build-store call, in a process of its own (nextest).
    unsafe {
        std::env::remove_var(oxy_custom_apps::build_store::BUCKET_VAR);
        std::env::set_var("OXY_STATE_DIR", dir.path());
    }
    dir
}

/// `js` stored as a world build's `world.js`, and that build.
pub(super) async fn seeded(js: &str) -> ModuleBuild {
    let key = store_key(Uuid::from_u128(0xA1), "toy");
    let id = Uuid::new_v4().to_string();
    let files = vec![(WORLD_MODULE_PATH.to_string(), js.as_bytes().to_vec())];
    oxy_custom_apps::build_store::put_build(key, &id, files)
        .await
        .expect("the build is stored");
    ModuleBuild {
        id: Arc::from(id.as_str()),
        schema_hash: [0; 16],
        store_key: Some(key),
    }
}

pub(super) fn v8(limits: ModuleLimits) -> HostModuleRunner {
    HostModuleRunner::with_limits(Some(Arc::new(WorldHost::new())), limits)
}

fn def() -> WorldDef {
    parse_world(WORLD).unwrap()
}

pub(super) fn params(json: serde_json::Value) -> WorldParams {
    Arc::new(json.as_object().unwrap().clone())
}

pub(super) fn call<'a>(
    def: &'a WorldDef,
    build: &'a ModuleBuild,
    params: WorldParams,
) -> ModuleCall<'a> {
    ModuleCall {
        def,
        build,
        cx: WorldContext {
            params,
            stage: Arc::from("daily"),
            seed: 9,
            settled_through: 100,
        },
    }
}

/// `n` rows of one store, `t = 10..`, `sales.units = 1, 2, …` (a semantic member, as the
/// reader keys it).
fn rows(n: usize) -> StageRows {
    StageRows {
        entity: vec![Arc::from("A"); n],
        t: (10..10 + n as i64).collect(),
        columns: [(
            "sales.units".to_string(),
            Column::F64((1..=n).map(|v| Some(v as f64)).collect()),
        )]
        .into(),
    }
}

fn refused(e: PortError) -> String {
    match e {
        PortError::Refused(m) => m,
        other => panic!("expected Refused, got {other:?}"),
    }
}

const OBSERVE_BY_HOURS: &str = r#"
export function observe(rows, cx, aux) {
  const n = rows.length;
  const kind = new Uint8Array(n);
  const hi = new Float64Array(n);
  for (let i = 0; i < n; i++) {
    const h = aux["sales.hours"][i];
    kind[i] = h === 0 ? 5 : h < cx.params.min_hours ? 1 : 0;
    hi[i] = kind[i] === 1 ? Infinity : rows["sales.units"][i];
  }
  return { length: n, series: rows.series, target: Array.from({ length: n }, () => "units"),
           t: rows.t, lo: rows["sales.units"], hi, kind };
}
"#;

#[tokio::test(flavor = "multi_thread")]
async fn observe_marks_closed_and_right() {
    let _dir = store_dir();
    let (def, build) = (def(), seeded(OBSERVE_BY_HOURS).await);
    let aux = StageRows {
        columns: [(
            "sales.hours".to_string(),
            Column::I64(vec![Some(8), Some(0), Some(2)]),
        )]
        .into(),
        ..rows(3)
    };
    let c = call(&def, &build, params(serde_json::json!({ "min_hours": 4 })));
    let got = v8(LIMITS).observe(&c, &rows(3), Some(&aux)).await.unwrap();
    assert_eq!(got.entity, vec![Arc::from("A"); 3]);
    assert_eq!(got.target, vec![TargetId::from("units"); 3]);
    assert_eq!(got.t, vec![10, 11, 12]);
    assert_eq!(got.lo, vec![1.0, 2.0, 3.0]);
    assert_eq!(got.hi, vec![1.0, 2.0, f64::INFINITY]);
    assert_eq!(
        got.kind,
        vec![CensorKind::Exact, CensorKind::Closed, CensorKind::Right]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_derive_returns_input() {
    let _dir = store_dir();
    let (def, build) = (def(), seeded(OBSERVE_BY_HOURS).await);
    let c = call(&def, &build, WorldParams::default());
    let m = v8(LIMITS);
    assert_eq!(m.derive(&c, rows(4)).await.unwrap(), rows(4));
    assert!(
        m.events(&c, &rows(4)).await.unwrap().is_empty(),
        "no events export: none"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn derive_and_events_answer_through_the_world() {
    let _dir = store_dir();
    let js = r#"
export function derive(rows) {
  const revenue = Float64Array.from(rows["sales.units"], (u) => u * 2);
  return { length: rows.length, series: rows.series, t: rows.t, "sales.units": rows["sales.units"], "sales.revenue": revenue };
}
export function events(rows) {
  return { length: 1, event: ["stockout"], series: [rows.series[0]], t: Int32Array.of(rows.t[0]),
           threshold: Float64Array.of(0.5), lostLo: Float64Array.of(1), lostHi: Float64Array.of(Infinity) };
}
export function observe(rows) { throw new Error("not called"); }
"#;
    let (def, build) = (def(), seeded(js).await);
    let c = call(&def, &build, WorldParams::default());
    let m = v8(LIMITS);
    let derived = m.derive(&c, rows(2)).await.unwrap();
    assert_eq!(derived.entity, rows(2).entity);
    assert_eq!(derived.t, vec![10, 11]);
    assert_eq!(
        derived.columns["sales.revenue"],
        Column::F64(vec![Some(2.0), Some(4.0)])
    );
    let events = m.events(&c, &rows(2)).await.unwrap();
    assert_eq!(events.event, vec![EventId::from("stockout")]);
    assert_eq!(events.series, vec![SeriesKey::new("toy", "units", "A")]);
    assert_eq!(events.t, vec![10]);
    assert_eq!(events.lost_hi, vec![f64::INFINITY]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_window_observes_nothing() {
    let _dir = store_dir();
    let (def, build) = (def(), seeded(OBSERVE_BY_HOURS).await);
    let c = call(&def, &build, params(serde_json::json!({ "min_hours": 4 })));
    let aux = StageRows {
        columns: [("sales.hours".to_string(), Column::I64(vec![]))].into(),
        ..rows(0)
    };
    let got = v8(LIMITS).observe(&c, &rows(0), Some(&aux)).await.unwrap();
    assert_eq!(got, ObservedRows::default());
}

/// The module sees `cx.seed` as its low 53 bits, exact as a JS number.
#[tokio::test(flavor = "multi_thread")]
async fn a_large_seed_reaches_the_module_exactly() {
    let _dir = store_dir();
    let js = r#"
export function observe(rows, cx) {
  return { length: 1, series: [rows.series[0]], target: ["units"], t: Int32Array.of(rows.t[0]),
           lo: Float64Array.of(cx.seed), hi: Float64Array.of(cx.seed % 1024), kind: new Uint8Array(1) };
}
"#;
    let (def, build) = (def(), seeded(js).await);
    let mut c = call(&def, &build, WorldParams::default());
    c.cx.seed = u64::MAX - 5;
    let got = v8(LIMITS).observe(&c, &rows(1), None).await.unwrap();
    let want = (u64::MAX - 5) & ((1 << 53) - 1);
    assert_eq!(got.lo, vec![want as f64]);
    assert_eq!(
        got.hi,
        vec![(want % 1024) as f64],
        "exact in JS, not rounded"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_observe_is_refused() {
    let _dir = store_dir();
    let (def, build) = (
        def(),
        seeded("export function derive(r) { return r; }").await,
    );
    let c = call(&def, &build, WorldParams::default());
    let e = v8(LIMITS).observe(&c, &rows(2), None).await.unwrap_err();
    assert_eq!(refused(e), "module exports no observe");
}

#[tokio::test(flavor = "multi_thread")]
async fn throwing_observe_names_the_row() {
    let _dir = store_dir();
    let js = r#"
class DecisionRowError extends Error {
  name = "DecisionRowError";
  constructor(row, message) { super(message); this.row = row; }
}
export function observe(rows) { throw new DecisionRowError(3, "no hours for this day"); }
"#;
    let (def, build) = (def(), seeded(js).await);
    let c = call(&def, &build, WorldParams::default());
    let m = refused(v8(LIMITS).observe(&c, &rows(5), None).await.unwrap_err());
    // Row 3 is t = 13. The module's message is its own text: logged, never in the error.
    assert_eq!(m, "observe: threw at row 3 (step 13)");
}

/// A throw, a row throw and a load failure each name the export and the class only: the
/// module's own text, here an entity key and a measured value, is in none of them.
#[tokio::test(flavor = "multi_thread")]
async fn no_module_text_reaches_the_error() {
    let _dir = store_dir();
    let def = def();
    let cases = [
        (
            r#"export function observe(rows) { throw new Error("k=" + rows.series[1] + " v=" + rows["sales.units"][1]); }"#,
            "observe: threw",
        ),
        (
            r#"
class DecisionRowError extends Error {
  name = "DecisionRowError";
  constructor(row, message) { super(message); this.row = row; }
}
export function observe(rows) {
  throw new DecisionRowError(1, "k=" + rows.series[1] + " v=" + rows["sales.units"][1]);
}"#,
            "observe: threw at row 1 (step 11)",
        ),
        (
            r#"throw new Error("k=A v=2"); export function observe(rows) {}"#,
            "observe: the world module did not load",
        ),
    ];
    for (js, want) in cases {
        let build = seeded(js).await;
        let c = call(&def, &build, WorldParams::default());
        let m = refused(v8(LIMITS).observe(&c, &rows(3), None).await.unwrap_err());
        assert_eq!(m, want, "{js}");
        assert!(!m.contains("k=") && !m.contains("v=2"), "{m}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn short_answer_is_refused() {
    let _dir = store_dir();
    let js = r#"
export function observe(rows) {
  const n = rows.length - 1;
  return { length: rows.length, series: rows.series.slice(0, n), target: Array(n).fill("units"),
           t: rows.t.slice(0, n), lo: rows["sales.units"].slice(0, n), hi: rows["sales.units"].slice(0, n),
           kind: new Uint8Array(n) };
}
"#;
    let (def, build) = (def(), seeded(js).await);
    let c = call(&def, &build, WorldParams::default());
    let m = refused(v8(LIMITS).observe(&c, &rows(3), None).await.unwrap_err());
    // The host's detail can quote the module's answer: logged, and the class is the error.
    assert_eq!(m, "observe: returned the wrong shape");
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_target_and_bad_kind_are_refused() {
    let _dir = store_dir();
    let js = r#"
export function observe(rows) {
  const n = rows.length;
  return { length: n, series: rows.series, target: Array(n).fill("sales"),
           t: rows.t, lo: rows["sales.units"], hi: rows["sales.units"], kind: new Uint8Array(n) };
}
"#;
    let (def, build) = (def(), seeded(js).await);
    let c = call(&def, &build, WorldParams::default());
    let m = refused(v8(LIMITS).observe(&c, &rows(1), None).await.unwrap_err());
    // The unknown entry is the module's own text: named by its row only.
    assert_eq!(m, "observe: unknown target at row 0");

    let js = r#"
export function observe(rows) {
  const n = rows.length;
  return { length: n, series: rows.series, target: Array(n).fill("units"),
           t: rows.t, lo: rows["sales.units"], hi: rows["sales.units"], kind: new Uint8Array(n).fill(7) };
}
"#;
    let build = seeded(js).await;
    let c = call(&def, &build, WorldParams::default());
    let m = refused(v8(LIMITS).observe(&c, &rows(1), None).await.unwrap_err());
    assert!(m.contains("kind 7"), "{m}");
}

#[tokio::test(flavor = "multi_thread")]
async fn endless_observe_is_terminated() {
    let _dir = store_dir();
    let (def, build) = (
        def(),
        seeded("export function observe(rows) { while (true) {} }").await,
    );
    let c = call(&def, &build, WorldParams::default());
    let m = v8(ModuleLimits {
        heap_mb: 64,
        call_secs: 1,
    });
    let answer = tokio::time::timeout(Duration::from_secs(10), m.observe(&c, &rows(2), None))
        .await
        .expect("the watchdog stops the module within 10 s");
    let m = refused(answer.unwrap_err());
    assert!(m.contains("time limit") && m.contains("1 s"), "{m}");
}

/// A host that counts its opens: a refusal "before V8" opens nothing.
#[derive(Default)]
struct CountingHost(AtomicUsize);

#[async_trait::async_trait]
impl WorldModuleHost for CountingHost {
    async fn open(&self, _: OpenWorldModule) -> Result<OpenedModule, DecisionHostError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(DecisionHostError::Spawn(
            "the counting host opens nothing".into(),
        ))
    }
}

fn counted() -> (Arc<CountingHost>, HostModuleRunner) {
    let host = Arc::new(CountingHost::default());
    let runner = HostModuleRunner::with_limits(Some(host.clone()), LIMITS);
    (host, runner)
}

#[tokio::test]
async fn t_outside_i32_is_refused_before_v8() {
    let def = def();
    let build = ModuleBuild {
        id: Arc::from("b-1"),
        schema_hash: [0; 16],
        store_key: Some(Uuid::from_u128(7)),
    };
    let (host, m) = counted();
    let c = call(&def, &build, WorldParams::default());
    let mut far = rows(2);
    far.t[1] = i64::from(i32::MAX) + 1;
    let e = m.observe(&c, &far, None).await.unwrap_err();
    assert_eq!(refused(e), "t outside i32 at row 1");
    assert_eq!(host.0.load(Ordering::SeqCst), 0, "V8 was never opened");
    // A host fault is retryable, unlike a module fault.
    let e = m.observe(&c, &rows(2), None).await.unwrap_err();
    assert!(matches!(e, PortError::Unavailable(_)), "{e:?}");
}

#[tokio::test]
async fn a_non_scalar_param_or_a_keyless_build_is_refused_before_v8() {
    let def = def();
    let build = ModuleBuild {
        id: Arc::from("b-1"),
        schema_hash: [0; 16],
        store_key: Some(Uuid::from_u128(7)),
    };
    let (host, m) = counted();
    for bad in [
        serde_json::json!([1]),
        serde_json::json!(null),
        serde_json::json!({"a": 1}),
    ] {
        let c = call(&def, &build, params(serde_json::json!({ "bad": bad })));
        let e = m.observe(&c, &rows(1), None).await.unwrap_err();
        assert_eq!(
            refused(e),
            "param bad must be a finite number, string or boolean"
        );
    }
    let keyless = ModuleBuild {
        store_key: None,
        ..build.clone()
    };
    let c = call(&def, &keyless, WorldParams::default());
    let e = m.observe(&c, &rows(1), None).await.unwrap_err();
    assert_eq!(refused(e), "build has no store key");
    assert_eq!(host.0.load(Ordering::SeqCst), 0, "V8 was never opened");
}

#[tokio::test]
async fn ingest_is_deferred() {
    let def = def();
    let build = ModuleBuild::builtin([0; 16]);
    let (host, m) = counted();
    let c = call(&def, &build, WorldParams::default());
    let e = m.ingest(&c, "pusher", &rows(1)).await.unwrap_err();
    assert_eq!(
        refused(e),
        "module ingest is not supported yet: worlds with warehouse producers can't run a module"
    );
    assert_eq!(host.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn no_host_keeps_the_plan3_refusal() {
    const WANT: &str =
        "module worlds run from plan 5: publish a build with `oxyc airdynamic publish`";
    let def = def();
    let build = ModuleBuild::builtin([0; 16]);
    let c = call(&def, &build, WorldParams::default());
    let (m, rows) = (HostModuleRunner::new(None), StageRows::default());
    assert_eq!(refused(m.derive(&c, rows.clone()).await.unwrap_err()), WANT);
    assert_eq!(refused(m.observe(&c, &rows, None).await.unwrap_err()), WANT);
    assert_eq!(refused(m.events(&c, &rows).await.unwrap_err()), WANT);
    assert_eq!(
        refused(m.ingest(&c, "pusher", &rows).await.unwrap_err()),
        WANT
    );
}

#[test]
fn a_worlds_store_key_is_v5_of_its_name_in_the_workspace() {
    let ws = Uuid::from_u128(0xA1);
    assert_eq!(
        store_key(ws, "toy"),
        Uuid::new_v5(&ws, b"airdynamic:toy"),
        "publish (Task 5) and the runner must agree on it"
    );
    assert_ne!(
        store_key(ws, "toy"),
        store_key(Uuid::from_u128(0xA2), "toy")
    );
}
