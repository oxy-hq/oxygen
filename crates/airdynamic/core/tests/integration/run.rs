//! `run_world` (design §11.2 steps 1–6, 10–11; L4 and L5 stubbed) end to end over the fakes:
//! step order, the retryable refusals, the lease lost at the stamp or after the commit, the
//! empty window, and P12's window.

mod builtin;
mod traced;
mod warehouse;

use crate::fakes::{
    FakeClock, FakeDefinitions, FakeEffects, FakeLedger, FakeModule, FakeRegistry, FakeSemantic,
    FakeStore,
};
use oxy_airdynamic::KERNEL_VERSION;
use oxy_airdynamic::batch::{RunStamp, TargetId};
use oxy_airdynamic::error::KernelError;
use oxy_airdynamic::ports::control::{
    ClaimOutcome, Clock, CompiledWorld, ModuleBuild, RunLedger, ScoreJob,
};
use oxy_airdynamic::ports::module::WorldModuleRunner;
use oxy_airdynamic::ports::semantic::{Column, StageRows};
use oxy_airdynamic::ports::store::{RunKind, RunRef, Window};
use oxy_airdynamic::ports::{Ports, RecordPorts, RecordTarget};
use oxy_airdynamic::prediction::{RecordCall, record_predictions};
use oxy_airdynamic::rows::ProducerRows;
use oxy_airdynamic::run::{run_world, window};
use oxy_airdynamic::run_error::RunError;
use oxy_airdynamic_wire::codes::{CensorKind, CheckCode, PredictionSource, WorldKind};
use oxy_airdynamic_wire::ids::{PredictionKey, obs_version, prediction_id};
use oxy_airdynamic_wire::world::{Step, WorldDef, parse_world};
use std::collections::BTreeMap;
use std::sync::Arc;
use traced::{Trace, TracedDefinitions, TracedEffects, TracedLedger, TracedSemantic, TracedStore};
use uuid::Uuid;

const TOY: &str = r#"
name: toy
module: ./toy.world.ts
stages:
  - name: daily
    grain: { entity: stores.store, time: sales.day, step: day }
    season: 2
targets:
  - { name: units, stage: daily, actual: sales.units, support: [0, .inf] }
  - { name: sold, stage: daily, actual: sales.any, support: [0, 1], kind: occurrence }
  - { name: size, stage: daily, actual: sales.size, support: [0, .inf], given: sold }
  - { name: asks, stage: daily, actual: po.requested, support: [0, .inf], first_seen: true }
producers:
  - name: pusher
    source: push
    targets: [units, size]
scoring:
  schedule: "0 5 * * *"
  observation_lag: 1d
  settle_after: 2d
  restatement_lookback: 5d
  horizons: [1, 3]
  coverage: [0.8]
"#;

const WS: Uuid = Uuid::from_u128(0x10);
const DAY_US: i64 = 86_400_000_000;
const HOUR_US: i64 = 3_600_000_000;
/// Day 106 at 06:30Z: the window is `[100, 105]`, settled through 104.
const NOW: i64 = 106 * DAY_US + 6 * HOUR_US + HOUR_US / 2;
const MEASURES: [&str; 4] = ["po.requested", "sales.any", "sales.size", "sales.units"];

fn def() -> WorldDef {
    parse_world(TOY).unwrap()
}

fn world(schema_hash: [u8; 16]) -> CompiledWorld {
    CompiledWorld {
        def: def(),
        revision: Arc::from("rev-1"),
        schema_hash,
    }
}

fn build() -> ModuleBuild {
    ModuleBuild {
        store_key: None,
        id: Arc::from("build-1"),
        schema_hash: [0; 16],
    }
}

fn job() -> ScoreJob {
    ScoreJob {
        workspace_id: WS,
        world: Arc::from("toy"),
        world_kind: WorldKind::Real,
        force_from: None,
    }
}

/// One fake stack behind the traced wrappers.
struct Stack {
    trace: Arc<Trace>,
    clock: Arc<FakeClock>,
    store: Arc<TracedStore>,
    ledger: Arc<TracedLedger>,
    semantic: Arc<FakeSemantic>,
    definitions: Arc<FakeDefinitions>,
    effects: Arc<FakeEffects>,
    registry: Arc<FakeRegistry>,
    module: Arc<dyn WorldModuleRunner>,
}

impl Stack {
    /// The stack at `NOW`, with the toy world compiled at `rev-1` under `schema_hash`.
    fn new(schema_hash: Option<[u8; 16]>) -> Self {
        let trace = Arc::new(Trace::default());
        let clock = Arc::new(FakeClock::at(NOW));
        let ledger = Arc::new(FakeLedger::new(clock.clone(), "rev-1", Some(build())));
        let definitions = Arc::new(FakeDefinitions::default());
        if let Some(h) = schema_hash {
            definitions.insert(WS, world(h));
        }
        Self {
            store: Arc::new(TracedStore::new(Arc::new(FakeStore::new()), trace.clone())),
            ledger: Arc::new(TracedLedger::new(ledger, trace.clone())),
            semantic: Arc::new(FakeSemantic::default()),
            effects: Arc::new(FakeEffects::default()),
            registry: Arc::new(FakeRegistry::default()),
            module: Arc::new(FakeModule),
            definitions,
            clock,
            trace,
        }
    }

    fn ports(&self) -> Ports {
        Ports {
            store: self.store.clone(),
            semantic: Arc::new(TracedSemantic {
                inner: self.semantic.clone(),
                trace: self.trace.clone(),
            }),
            module: self.module.clone(),
            definitions: Arc::new(TracedDefinitions {
                inner: self.definitions.clone(),
                trace: self.trace.clone(),
            }),
            ledger: self.ledger.clone(),
            effects: Arc::new(TracedEffects {
                inner: self.effects.clone(),
                trace: self.trace.clone(),
            }),
            registry: self.registry.clone(),
            clock: self.clock.clone(),
        }
    }

    fn fake_store(&self) -> &FakeStore {
        &self.store.inner
    }

    /// The pusher's `units` and `size` predictions for entity A at t = 101, recorded the day
    /// before at noon through the one writer.
    async fn record_pusher(&self) {
        let at = self.clock.now_us();
        self.clock.set(issued(101));
        let p = RecordPorts {
            store: self.store.clone(),
            ledger: self.ledger.clone(),
            registry: self.registry.clone(),
            clock: self.clock.clone(),
        };
        let target = RecordTarget {
            workspace_id: WS,
            world: "toy".into(),
            app_id: Uuid::from_u128(9),
            environment: "production".into(),
        };
        let w = world([0; 16]);
        let c = RecordCall {
            at: &target,
            world: &w,
            world_kind: WorldKind::Real,
            source: PredictionSource::HostOp,
        };
        let out = record_predictions(&p, &c, pusher_rows()).await.unwrap();
        assert_eq!(out.accepted, 2, "{:?}", out.rejected);
        self.clock.set(at);
        self.trace.clear();
    }

    /// The semantic rows for entity A: one per (t, units, sold, size).
    fn observe(&self, rows: &[(i64, Option<f64>, f64, f64)]) {
        let n = rows.len();
        let f = |v: Vec<Option<f64>>| Column::F64(v);
        let cols = [
            ("po.requested", f(vec![Some(1.0); n])),
            ("sales.any", f(rows.iter().map(|r| Some(r.2)).collect())),
            ("sales.size", f(rows.iter().map(|r| Some(r.3)).collect())),
            ("sales.units", f(rows.iter().map(|r| r.1).collect())),
        ];
        let stage = StageRows {
            entity: vec![Arc::from("A"); n],
            t: rows.iter().map(|r| r.0).collect(),
            columns: cols
                .into_iter()
                .map(|(k, c)| (k.to_string(), c))
                .collect::<BTreeMap<_, _>>(),
        };
        self.semantic.set(&MEASURES, stage);
    }

    async fn run(&self) -> Result<RunStamp, RunError> {
        run_world(&self.ports(), &job()).await
    }

    async fn run_job(&self, job: &ScoreJob) -> Result<RunStamp, RunError> {
        run_world(&self.ports(), job).await
    }

    /// The run ref `run_id` committed under.
    fn run_ref(&self, run_id: &str) -> RunRef {
        let committed = self.fake_store().committed_runs();
        committed
            .into_iter()
            .find(|r| &*r.run_id == run_id)
            .expect("committed")
    }
}

fn issued(t: i64) -> i64 {
    (t - 1) * DAY_US + 12 * HOUR_US
}

fn pusher_rows() -> ProducerRows {
    ProducerRows {
        producer: Arc::from("pusher"),
        target: vec![TargetId::from("units"), TargetId::from("size")],
        entity: vec![Arc::from("A"); 2],
        t: vec![101; 2],
        issued_at: vec![issued(101); 2],
        model_version: vec![Arc::from("v1"); 2],
        config_hash: vec![Arc::from("c1"); 2],
        levels: vec![0.1, 0.5, 0.9],
        q: vec![10.0, 20.0, 40.0, 10.0, 20.0, 40.0],
        point: vec![None; 2],
        prob: vec![None; 2],
        epistemic_sd: vec![None; 2],
        features: BTreeMap::new(),
        feature_available_at: BTreeMap::new(),
    }
}

fn pid(target: &str) -> [u8; 16] {
    let series = format!("toy|{target}|A");
    prediction_id(&PredictionKey {
        world: "toy",
        world_kind: WorldKind::Real,
        target,
        series_key: &series,
        producer: "pusher",
        model_version: "v1",
        config_hash: "c1",
        issued_at_us: issued(101),
        target_step: 101,
    })
}

fn exact(y: f64) -> [u8; 16] {
    obs_version(y, y, CensorKind::Exact)
}

/// A, t = 101: units 15, sold, size 15; t = 102: units null (a `Missing` finding).
const DAY_101: [(i64, Option<f64>, f64, f64); 2] =
    [(101, Some(15.0), 1.0, 15.0), (102, None, 1.0, 15.0)];

#[tokio::test]
async fn steps_in_order() {
    let s = Stack::new(Some([0; 16]));
    s.record_pusher().await;
    s.observe(&DAY_101);
    let stamp = s.run().await.unwrap();
    assert_eq!(
        s.trace.ops(),
        vec![
            "claim",
            "load",
            "stamp",
            "committed",
            "rows",
            "append",
            "execute",
            "commit",
            "record_checks",
            "advance",
        ]
    );
    assert_eq!(s.fake_store().committed_reads(), 1, "exactly one read");
    assert_eq!(
        stamp,
        RunStamp {
            revision: "rev-1".into(),
            module_build: "build-1".into(),
            kernel: Arc::from(KERNEL_VERSION),
            world_kind: WorldKind::Real,
        }
    );
    let run = s.run_ref("run-0001");
    assert_eq!(run.kind, RunKind::Score);
    assert_eq!(run.source, PredictionSource::Warehouse);
    assert_eq!(run.stamp, stamp);
    assert_eq!(run.written_at_us, NOW, "the stamped value");
    assert_eq!(
        s.store.detection_watermarks().last(),
        Some(&105),
        "L4 stub: the window's end"
    );
    let calls = s.effects.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].1.is_empty(), "L5 is stubbed: no effects");
    let scored = s.fake_store().scored(WS, "toy");
    assert_eq!(scored[&pid("units")], (CensorKind::Exact, exact(15.0)));
    assert_eq!(scored[&pid("size")], (CensorKind::Exact, exact(15.0)));
    let summary = s.ledger.inner.check_rows(&run);
    assert!(summary.check.contains(&CheckCode::Missing), "{summary:?}");
    assert_eq!(s.ledger.claimed(), vec![None]);
    let again = s.ledger.inner.claim(&job()).await.unwrap();
    let ClaimOutcome::Claimed(c) = again else {
        panic!("the lease was released");
    };
    assert_eq!(c.watermark, Some(105), "advanced to the window's end");
}

#[tokio::test]
async fn read_scope_is_filled_from_the_world() {
    let s = Stack::new(Some([0; 16]));
    s.observe(&DAY_101);
    s.run().await.unwrap();
    let scope = s.store.last_scope().unwrap();
    assert_eq!(
        scope.window,
        Window {
            from: 100,
            to: 105,
            settled_through: 104
        }
    );
    assert_eq!(scope.obs_from, 98, "from − season");
    assert_eq!(scope.first_seen, vec![TargetId::from("asks")]);
    assert_eq!(
        scope.warehouse_issued_from_us,
        97 * DAY_US,
        "step start of from − max(horizons)"
    );
    assert_eq!(scope.warehouse_issued_to_us, NOW);
    assert_eq!(
        (scope.workspace_id, &*scope.world, scope.world_kind),
        (WS, "toy", WorldKind::Real)
    );
}

#[tokio::test]
async fn not_compiled_is_retryable() {
    let s = Stack::new(None);
    let err = s.run().await.unwrap_err();
    assert!(matches!(err, RunError::NotCompiled { .. }), "{err:?}");
    assert!(err.retryable());
    assert_eq!(s.trace.ops(), vec!["claim", "load"]);
}

#[tokio::test]
async fn schema_mismatch_is_retryable_and_writes_nothing() {
    let s = Stack::new(Some([1; 16]));
    let err = s.run().await.unwrap_err();
    assert!(matches!(err, RunError::BuildMismatch { .. }), "{err:?}");
    assert!(err.retryable());
    assert_eq!(
        s.trace.ops(),
        vec!["claim", "load"],
        "no stamp, no store call"
    );
    assert_eq!(s.ledger.inner.last_written_at(&job()), None);
    assert!(s.fake_store().committed_runs().is_empty());
}

#[tokio::test]
async fn busy_is_retryable() {
    let s = Stack::new(Some([0; 16]));
    let held = s.ledger.inner.claim(&job()).await.unwrap();
    assert!(matches!(held, ClaimOutcome::Claimed(_)));
    let err = s.run().await.unwrap_err();
    assert!(matches!(err, RunError::Busy { .. }), "{err:?}");
    assert!(err.retryable());
    assert_eq!(s.trace.ops(), vec!["claim"]);
}

#[tokio::test]
async fn mixed_grain_world_is_refused() {
    let s = Stack::new(None);
    let mut w = world([0; 16]);
    let mut other = w.def.stages[0].clone();
    other.name = "hourly".into();
    other.grain.step = Step::Hour;
    w.def.stages.push(other);
    s.definitions.insert(WS, w);
    let err = s.run().await.unwrap_err();
    assert!(
        matches!(err, RunError::Kernel(KernelError::Param(_))),
        "{err:?}"
    );
    assert!(!err.retryable());
    assert_eq!(
        s.trace.ops(),
        vec!["claim", "load"],
        "refused before the stamp"
    );
    assert_eq!(s.ledger.inner.last_written_at(&job()), None);
    assert!(s.fake_store().committed_runs().is_empty());
}

/// Review Focus 2: the lease expires between the commit and the advance.
#[tokio::test]
async fn lease_lost_after_commit() {
    let s = Stack::new(Some([0; 16]));
    s.record_pusher().await;
    s.observe(&DAY_101);
    s.ledger.expire_at("record_checks");
    let err = s.run().await.unwrap_err();
    assert!(matches!(err, RunError::LeaseLost), "{err:?}");
    assert!(!err.retryable());
    let first = s.run_ref("run-0001");
    assert!(
        !s.ledger.inner.check_rows(&first).check.is_empty(),
        "the summary sits beside the committed rows"
    );
    assert_eq!(
        s.fake_store().scored(WS, "toy")[&pid("units")].1,
        exact(15.0)
    );

    // A later run sees the watermark unmoved, and its newer observation wins the dedupe.
    s.clock.advance(HOUR_US);
    s.observe(&[(101, Some(18.0), 1.0, 15.0), (102, None, 1.0, 15.0)]);
    s.run().await.unwrap();
    assert_eq!(s.ledger.claimed(), vec![None, None], "watermark unchanged");
    let scored = s.fake_store().scored(WS, "toy");
    assert_eq!(scored[&pid("units")], (CensorKind::Exact, exact(18.0)));
}

/// The CARRY: a stamp that answers `LeaseLost` appends nothing, and the next run emits the
/// retraction the lost run owed.
#[tokio::test]
async fn lease_lost_at_stamp_appends_nothing_and_the_next_run_retracts() {
    let s = Stack::new(Some([0; 16]));
    s.record_pusher().await;
    s.observe(&DAY_101);
    s.run().await.unwrap();
    assert_eq!(
        s.fake_store().scored(WS, "toy")[&pid("size")].0,
        CensorKind::Exact
    );

    // The occurrence flips to not occurred; the run that should retract loses its lease.
    s.clock.advance(HOUR_US);
    s.observe(&[(101, Some(15.0), 0.0, 15.0), (102, None, 1.0, 15.0)]);
    s.ledger.expire_at("stamp");
    s.trace.clear();
    let err = s.run().await.unwrap_err();
    assert!(matches!(err, RunError::LeaseLost), "{err:?}");
    assert_eq!(s.trace.ops(), vec!["claim", "load", "stamp"]);
    assert_eq!(s.fake_store().rows_in("run-0002"), 0, "appends nothing");
    let committed = s.fake_store().committed_runs();
    assert!(
        committed.iter().all(|r| &*r.run_id != "run-0002"),
        "no commit marker"
    );
    assert_eq!(s.effects.calls().len(), 1, "no effects for the lost run");

    s.clock.advance(HOUR_US);
    s.run().await.unwrap();
    let scored = s.fake_store().scored(WS, "toy");
    assert_eq!(
        scored[&pid("size")].0,
        CensorKind::Closed,
        "the owed retraction"
    );
    assert_eq!(scored[&pid("units")].0, CensorKind::Exact);
}

/// Review Focus 5: an inverted window is `Ok`, writes empty batches under one commit marker,
/// and never moves the watermark backward.
#[tokio::test]
async fn empty_window() {
    let s = Stack::new(Some([0; 16]));
    s.observe(&DAY_101);
    s.run().await.unwrap();
    // Three days earlier, the window would end at 102; a rescore from 200 inverts it.
    s.clock.set(NOW - 3 * DAY_US);
    let rescore = ScoreJob {
        force_from: Some(200),
        ..job()
    };
    s.run_job(&rescore).await.unwrap();
    let committed = s.fake_store().committed_runs();
    assert_eq!(committed.len(), 2, "one commit marker per run");
    assert_eq!(&*committed[1].run_id, "run-0002");
    assert_eq!(s.fake_store().rows_in("run-0002"), 0, "empty batches");
    assert_eq!(
        committed[1].written_at_us,
        NOW + 1,
        "the stamp (last + 1), not the clock reading"
    );
    assert_eq!(
        s.ledger.advanced(),
        vec![105, 105],
        "max(window.to = 102, claim watermark)"
    );
    let infos = s.store.commits();
    assert_eq!(infos[1].watermark, Some(105));
    assert_eq!(infos[1].committed_at_us, NOW + 1);
    let scope = s.store.last_scope().unwrap();
    assert!(scope.window.to < scope.window.from, "{:?}", scope.window);
    s.clock.set(NOW);
    let ClaimOutcome::Claimed(c) = s.ledger.inner.claim(&job()).await.unwrap() else {
        panic!("the lease was released");
    };
    assert_eq!(c.watermark, Some(105), "never backward");
}

/// The window at America/New_York on the day after spring-forward, 2026-03-09 00:30 EDT
/// (04:30Z). This pins the spec's literal rule (§11.2 step 2): the lag is a UTC duration
/// subtracted from `now`, then `to_step` in the world's zone. `now − 1d` is 2026-03-08 04:30Z,
/// which is 2026-03-07 23:30 EST (the clocks sprang forward at 02:00 on 03-08), so `to` is
/// 03-07, not the local calendar's "yesterday" 03-08.
#[test]
fn window_at_dst_follows_the_literal_rule() {
    let mut d = def();
    d.stages[0].grain.timezone = Some("America/New_York".into());
    // 2026-03-07 = 20_519 days since the epoch.
    let now = 20_521 * DAY_US + 4 * HOUR_US + HOUR_US / 2;
    let got = window(&d, None, None, now).unwrap();
    assert_eq!(
        got,
        Window {
            from: 20_514,
            to: 20_519,
            settled_through: 20_518
        }
    );
}

#[test]
fn window_defaults() {
    let d = def();
    let w = |wm, force| window(&d, wm, force, NOW).unwrap();
    assert_eq!(
        w(None, None),
        Window {
            from: 100,
            to: 105,
            settled_through: 104
        },
        "first run: to − lookback"
    );
    assert_eq!(w(Some(103), None).from, 98, "watermark − lookback");
    assert_eq!(w(Some(103), Some(90)).from, 90, "force_from overrides");
    assert_eq!(w(None, Some(90)).from, 90);

    let mut unset = def();
    unset.scoring.restatement_lookback = None;
    let got = window(&unset, None, None, NOW).unwrap();
    assert_eq!(got.from, 103, "settle_after when the lookback is unset");
}

#[test]
fn window_refuses_mixed_grain() {
    let step = |s: Step| {
        let mut d = def();
        let mut other = d.stages[0].clone();
        other.name = "other".into();
        other.grain.step = s;
        d.stages.push(other);
        d
    };
    assert!(window(&step(Step::Day), None, None, NOW).is_ok());
    let err = window(&step(Step::Hour), None, None, NOW).unwrap_err();
    assert!(matches!(err, KernelError::Param(_)), "{err:?}");

    let mut tz = def();
    let mut other = tz.stages[0].clone();
    other.name = "other".into();
    other.grain.timezone = Some("America/Los_Angeles".into());
    tz.stages.push(other);
    let err = window(&tz, None, None, NOW).unwrap_err();
    assert!(matches!(err, KernelError::Param(_)), "{err:?}");

    let mut utc = def();
    let mut other = utc.stages[0].clone();
    other.name = "other".into();
    other.grain.timezone = Some("UTC".into());
    utc.stages.push(other);
    assert!(window(&utc, None, None, NOW).is_ok(), "None is UTC");

    let mut none = def();
    none.stages.clear();
    assert!(matches!(
        window(&none, None, None, NOW),
        Err(KernelError::Param(_))
    ));
}
