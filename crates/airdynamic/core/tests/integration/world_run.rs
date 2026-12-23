//! The hand-checked `toy` world (`fixtures/toy.dynamic.yml`) end to end through `run_world`:
//! every score cell derived by hand from design §8.2–§8.3, the run's findings and summary
//! (pre-flight ruling 4), and, in `rerun`, determinism and re-runs (ruling 3).
//!
//! `now` is day 106 at 06:30Z, so the window is `[100, 105]` and `settled_through = 104`. The
//! pusher predicts A at t = 101..104 with quantiles `[10, 20, 40]` at `[0.1, 0.5, 0.9]`; the
//! vendor predicts B at t = 101 with median 20. Every forecast is issued the day before at
//! 12:00Z.

mod first_seen;
mod rerun;
mod reversion;
mod unsettled;

use crate::fakes::{
    Appended, FakeClock, FakeDefinitions, FakeEffects, FakeLedger, FakeModule, FakeRegistry,
    FakeSemantic, FakeStore,
};
use oxy_airdynamic::batch::{RunStamp, ScoreBatch, TargetId};
use oxy_airdynamic::normal::norm_ppf;
use oxy_airdynamic::ports::control::{Clock, CompiledWorld, ModuleBuild, ScoreJob};
use oxy_airdynamic::ports::semantic::{Column, StageRows};
use oxy_airdynamic::ports::store::RunKind;
use oxy_airdynamic::ports::{Ports, RecordPorts, RecordTarget};
use oxy_airdynamic::prediction::{RecordCall, record_predictions};
use oxy_airdynamic::rows::{ProducerRows, ScoreLevels};
use oxy_airdynamic::run::run_world;
use oxy_airdynamic::run_error::RunError;
use oxy_airdynamic_wire::codes::{
    CensorKind, CheckCode, CoverState, LevelMetric, PredictionSource, WorldKind,
};
use oxy_airdynamic_wire::hash::{seed_for, unit_uniform};
use oxy_airdynamic_wire::ids::{PredictionKey, obs_version, prediction_id};
use oxy_airdynamic_wire::world::{WorldDef, parse_world};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use uuid::Uuid;

const TOY: &str = include_str!("fixtures/toy.dynamic.yml");
const WS: Uuid = Uuid::from_u128(0x11);
const DAY_US: i64 = 86_400_000_000;
const HOUR_US: i64 = 3_600_000_000;
/// Day 106 at 06:30Z: the window is `[100, 105]`, settled through 104.
const NOW: i64 = 106 * DAY_US + 6 * HOUR_US + HOUR_US / 2;
const EPS: f64 = 1e-12;
const UNITS: &str = "sales.units";
const AUX: [&str; 2] = ["on_hand", "open"];
const VENDOR: [&str; 3] = ["vf.issued_at", "vf.model_version", "vf.p50"];

fn toy_def() -> WorldDef {
    parse_world(TOY).unwrap()
}

fn job() -> ScoreJob {
    ScoreJob {
        workspace_id: WS,
        world: Arc::from("toy"),
        world_kind: WorldKind::Real,
        force_from: None,
    }
}

/// The day before `t` at 12:00Z.
fn issued(t: i64) -> i64 {
    (t - 1) * DAY_US + 12 * HOUR_US
}

/// One (entity, t) of the semantic model: `units` (null is `missing`), and the auxiliary flags
/// `observe` reads (`on_hand = 0` → right-censored, `open = 0` → closed).
#[derive(Debug, Clone, Copy)]
struct Cell {
    entity: &'static str,
    t: i64,
    units: Option<f64>,
    on_hand: f64,
    open: f64,
}

impl Cell {
    const fn exact(entity: &'static str, t: i64, units: f64) -> Self {
        Self {
            entity,
            t,
            units: Some(units),
            on_hand: 1.0,
            open: 1.0,
        }
    }
}

/// The toy world's observations, the table's rows in order.
const TOY_CELLS: [Cell; 6] = [
    Cell::exact("A", 101, 15.0),
    Cell {
        on_hand: 0.0,
        ..Cell::exact("A", 102, 30.0)
    },
    Cell::exact("A", 103, 20.0),
    Cell {
        open: 0.0,
        ..Cell::exact("A", 104, 12.0)
    },
    Cell::exact("B", 101, 30.0),
    Cell::exact("B", 105, 7.0),
];

fn f64s(cells: &[Cell], f: impl Fn(&Cell) -> Option<f64>) -> Column {
    Column::F64(cells.iter().map(f).collect())
}

fn stage_rows(cells: &[Cell], columns: BTreeMap<String, Column>) -> StageRows {
    StageRows {
        entity: cells.iter().map(|c| Arc::from(c.entity)).collect(),
        t: cells.iter().map(|c| c.t).collect(),
        columns,
    }
}

/// One fake stack over the toy world at `NOW`.
struct World {
    clock: Arc<FakeClock>,
    store: Arc<FakeStore>,
    ledger: Arc<FakeLedger>,
    semantic: Arc<FakeSemantic>,
    definitions: Arc<FakeDefinitions>,
    effects: Arc<FakeEffects>,
    registry: Arc<FakeRegistry>,
    world: CompiledWorld,
}

impl World {
    fn new(def: WorldDef) -> Self {
        Self::with_run_ids(def, false)
    }

    /// The stack, its ledger minting run ids downward when `descending` (a real ledger's ids
    /// carry no order).
    fn with_run_ids(def: WorldDef, descending: bool) -> Self {
        let clock = Arc::new(FakeClock::at(NOW));
        let build = ModuleBuild {
            store_key: None,
            id: Arc::from("build-1"),
            schema_hash: [0; 16],
        };
        let world = CompiledWorld {
            def,
            revision: Arc::from("rev-1"),
            schema_hash: [0; 16],
        };
        let definitions = Arc::new(FakeDefinitions::default());
        definitions.insert(WS, world.clone());
        Self {
            ledger: Arc::new(match descending {
                false => FakeLedger::new(clock.clone(), "rev-1", Some(build)),
                true => FakeLedger::new(clock.clone(), "rev-1", Some(build)).descending_run_ids(),
            }),
            store: Arc::new(FakeStore::new()),
            semantic: Arc::new(FakeSemantic::default()),
            effects: Arc::new(FakeEffects::default()),
            registry: Arc::new(FakeRegistry::default()),
            definitions,
            clock,
            world,
        }
    }

    fn ports(&self) -> Ports {
        Ports {
            store: self.store.clone(),
            semantic: self.semantic.clone(),
            module: Arc::new(FakeModule),
            definitions: self.definitions.clone(),
            ledger: self.ledger.clone(),
            effects: self.effects.clone(),
            registry: self.registry.clone(),
            clock: self.clock.clone(),
        }
    }

    async fn run(&self) -> Result<RunStamp, RunError> {
        run_world(&self.ports(), &job()).await
    }

    /// The stage read (`units`) and the auxiliary read (`on_hand`, `open`) for `cells`.
    fn observe(&self, cells: &[Cell]) {
        let units = [(UNITS.to_string(), f64s(cells, |c| c.units))].into();
        self.semantic.set(&[UNITS], stage_rows(cells, units));
        let aux = [
            (AUX[0].to_string(), f64s(cells, |c| Some(c.on_hand))),
            (AUX[1].to_string(), f64s(cells, |c| Some(c.open))),
        ]
        .into();
        self.semantic.set(&AUX, stage_rows(cells, aux));
    }

    /// The vendor's warehouse rows: (entity, t, median), model `v1`, issued the day before.
    fn vendor(&self, rows: &[(&'static str, i64, f64)]) {
        let cells: Vec<Cell> = rows.iter().map(|r| Cell::exact(r.0, r.1, r.2)).collect();
        let n = rows.len();
        let columns = [
            (
                VENDOR[0].to_string(),
                Column::I64(rows.iter().map(|r| Some(issued(r.1))).collect()),
            ),
            (
                VENDOR[1].to_string(),
                Column::Str(vec![Some(Arc::from("v1")); n]),
            ),
            (VENDOR[2].to_string(), f64s(&cells, |c| c.units)),
        ]
        .into();
        self.semantic.set(&VENDOR, stage_rows(&cells, columns));
    }

    /// The pusher's `[10, 20, 40]` forecasts of `units` at each (entity, t), recorded through
    /// the one writer at their issue time, one call per issue time.
    async fn push(&self, rows: &[(&'static str, i64)]) {
        let at = self.clock.now_us();
        let steps: BTreeSet<i64> = rows.iter().map(|r| r.1).collect();
        for t in steps {
            let entities: Vec<&str> = rows.iter().filter(|r| r.1 == t).map(|r| r.0).collect();
            self.clock.set(issued(t));
            let out = record_predictions(
                &self.record_ports(),
                &self.record_call(),
                pusher_rows(&entities, t),
            )
            .await
            .unwrap();
            assert_eq!(out.accepted as usize, entities.len(), "{:?}", out.rejected);
        }
        self.clock.set(at);
    }

    fn record_ports(&self) -> RecordPorts {
        RecordPorts {
            store: self.store.clone(),
            ledger: self.ledger.clone(),
            registry: self.registry.clone(),
            clock: self.clock.clone(),
        }
    }

    fn record_call(&self) -> RecordCall<'_> {
        RecordCall {
            at: &RECORD_TARGET,
            world: &self.world,
            world_kind: WorldKind::Real,
            source: PredictionSource::HostOp,
        }
    }

    /// Every score run's append, in order.
    fn score_runs(&self) -> Vec<Appended> {
        let runs = self.store.appended().into_iter();
        runs.filter(|a| a.run.kind == RunKind::Score).collect()
    }

    fn last_score_run(&self) -> Appended {
        self.score_runs().pop().expect("a score run appended")
    }
}

static RECORD_TARGET: std::sync::LazyLock<RecordTarget> =
    std::sync::LazyLock::new(|| RecordTarget {
        workspace_id: WS,
        world: "toy".into(),
        app_id: Uuid::from_u128(9),
        environment: "production".into(),
    });

fn pusher_rows(entities: &[&str], t: i64) -> ProducerRows {
    let n = entities.len();
    ProducerRows {
        producer: Arc::from("pusher"),
        target: vec![TargetId::from("units"); n],
        entity: entities.iter().map(|e| Arc::from(*e)).collect(),
        t: vec![t; n],
        issued_at: vec![issued(t); n],
        model_version: vec![Arc::from("v1"); n],
        config_hash: vec![Arc::from("c1"); n],
        levels: vec![0.1, 0.5, 0.9],
        q: [10.0, 20.0, 40.0].repeat(n),
        point: vec![None; n],
        prob: vec![None; n],
        epistemic_sd: vec![None; n],
        features: BTreeMap::new(),
        feature_available_at: BTreeMap::new(),
    }
}

/// The toy world, seeded: the table's observations, the pusher's four forecasts recorded and
/// the vendor's one row in the warehouse.
async fn toy() -> World {
    toy_with(false).await
}

/// [`toy`], its run ids descending when `descending`.
async fn toy_with(descending: bool) -> World {
    seed_toy(World::with_run_ids(toy_def(), descending)).await
}

/// `w` seeded with the toy world's rows (whatever its definition).
async fn seed_toy(w: World) -> World {
    w.observe(&TOY_CELLS);
    w.vendor(&[("B", 101, 20.0)]);
    w.push(&[("A", 101), ("A", 102), ("A", 103), ("A", 104)])
        .await;
    w
}

/// The pusher's id at (A, t), from the wire alone.
fn pusher_id(t: i64) -> [u8; 16] {
    prediction_id(&PredictionKey {
        world: "toy",
        world_kind: WorldKind::Real,
        target: "units",
        series_key: "toy|units|A",
        producer: "pusher",
        model_version: "v1",
        config_hash: "c1",
        issued_at_us: issued(t),
        target_step: t,
    })
}

/// The score row of `family` at (entity, t); exactly one.
fn row(s: &ScoreBatch, family: &str, entity: &str, t: i64) -> usize {
    let series = format!("toy|units|{entity}");
    let hits: Vec<usize> = (0..s.len())
        .filter(|&i| &*s.producer[i].family == family && *s.series[i].0 == series && s.t[i] == t)
        .collect();
    assert_eq!(hits.len(), 1, "{family} {entity} {t}: {hits:?}");
    hits[0]
}

/// (level, value, state) of `id`'s `metric` rows, by level.
fn level_rows(
    l: &ScoreLevels,
    id: &[u8; 16],
    m: LevelMetric,
) -> Vec<(f64, f64, Option<CoverState>)> {
    (0..l.len())
        .filter(|&i| l.prediction[i] == *id && l.metric[i] == m)
        .map(|i| (l.level[i], l.value[i], l.state[i]))
        .collect()
}

fn close(what: &str, got: f64, want: f64) {
    assert!(
        (got - want).abs() <= EPS,
        "{what}: got {got:?}, want {want:?}"
    );
}

/// One hand-derived row of the table.
struct Expect {
    family: &'static str,
    entity: &'static str,
    t: i64,
    kind: CensorKind,
    residual: f64,
    /// `pit_u` and the log score; `None` on a reference row (no distribution).
    dist: Option<(f64, f64)>,
    /// (τ, pinball).
    pinball: Vec<(f64, f64)>,
    /// (credit, state) at the 0.8 band.
    cover: Option<(f64, CoverState)>,
}

/// A102's `pit_u`: `F(30) + U·(1 − F(30)) = 0.7 + U·0.3`, `U` from the wire's seed of
/// (pusher A102, `right [30, ∞)`).
fn a102_pit() -> f64 {
    let ov = obs_version(30.0, f64::INFINITY, CensorKind::Right);
    0.7 + unit_uniform(seed_for(&pusher_id(102), &ov)) * 0.3
}

fn pusher(t: i64, kind: CensorKind, residual: f64) -> Expect {
    Expect {
        family: "pusher",
        entity: "A",
        t,
        kind,
        residual,
        dist: None,
        pinball: vec![],
        cover: None,
    }
}

fn expected() -> Vec<Expect> {
    vec![
        Expect {
            dist: Some((0.3, 0.04f64.ln())),
            pinball: vec![(0.1, 0.5), (0.5, 2.5), (0.9, 2.5)],
            cover: Some((1.0, CoverState::In)),
            ..pusher(101, CensorKind::Exact, -5.0)
        },
        Expect {
            dist: Some((a102_pit(), 0.3f64.ln())),
            pinball: vec![(0.1, 2.0), (0.5, 5.0), (0.9, 0.0)],
            cover: Some((2.0 / 3.0, CoverState::Indet)),
            ..pusher(102, CensorKind::Right, 10.0)
        },
        Expect {
            dist: Some((0.5, 0.02f64.ln())),
            pinball: vec![(0.1, 1.0), (0.5, 0.0), (0.9, 2.0)],
            cover: Some((1.0, CoverState::In)),
            ..pusher(103, CensorKind::Exact, 0.0)
        },
        Expect {
            family: "vendor",
            entity: "B",
            dist: Some((1.0 - 1e-6, f64::NEG_INFINITY)),
            pinball: vec![(0.5, 5.0)],
            cover: Some((0.0, CoverState::Out)),
            ..pusher(101, CensorKind::Exact, 10.0)
        },
        Expect {
            family: "ref:zero",
            // 15·τ over the default grid, as literals: nine levels, 0.75 at τ = .05 through
            // 14.25 at τ = .95.
            pinball: vec![
                (0.05, 0.75),
                (0.10, 1.5),
                (0.15, 2.25),
                (0.25, 3.75),
                (0.5, 7.5),
                (0.75, 11.25),
                (0.85, 12.75),
                (0.90, 13.5),
                (0.95, 14.25),
            ],
            ..pusher(101, CensorKind::Exact, 15.0)
        },
    ]
}

/// `pit_u`, `z = norm_ppf(pit_u)` and the log score (`−∞` exactly where `zero_mass`).
fn check_dist(s: &ScoreBatch, i: usize, what: &str, dist: Option<(f64, f64)>) {
    assert_eq!(s.has_dist[i], dist.is_some(), "{what}: has_dist");
    let Some((pit, log)) = dist else {
        assert_eq!(
            (s.pit_u[i], s.log_score[i], s.z[i]),
            (None, None, None),
            "{what}"
        );
        return;
    };
    close(&format!("{what} pit_u"), s.pit_u[i].unwrap(), pit);
    close(&format!("{what} z"), s.z[i].unwrap(), norm_ppf(pit));
    let got = s.log_score[i].unwrap();
    assert_eq!(
        s.zero_mass[i],
        log == f64::NEG_INFINITY,
        "{what}: zero_mass"
    );
    if log == f64::NEG_INFINITY {
        assert_eq!(got, f64::NEG_INFINITY, "{what}: log score");
    } else {
        close(&format!("{what} log score"), got, log);
    }
}

/// The 0.8 band's credit and state, in the score row (`n × L`, L = 1) and in its level row.
fn check_cover(a: &Appended, i: usize, what: &str, cover: Option<(f64, CoverState)>) {
    let id = a.scores.prediction[i];
    let rows = level_rows(&a.levels, &id, LevelMetric::Coverage);
    let Some((credit, state)) = cover else {
        assert!(rows.is_empty(), "{what}: no coverage rows on a reference");
        return;
    };
    close(&format!("{what} credit"), a.scores.cover.credit[i], credit);
    assert_eq!(a.scores.cover.state[i], state, "{what}: cover state");
    assert_eq!(rows.len(), 1, "{what}: {rows:?}");
    close(&format!("{what} level"), rows[0].0, 0.8);
    close(&format!("{what} level credit"), rows[0].1, credit);
    assert_eq!(rows[0].2, Some(state), "{what}: level state");
}

fn check_row(a: &Appended, e: &Expect) {
    let s = &a.scores;
    let what = format!("{} {}{}", e.family, e.entity, e.t);
    let i = row(s, e.family, e.entity, e.t);
    assert_eq!(s.kind[i], e.kind, "{what}: kind");
    close(&format!("{what} residual"), s.residual[i], e.residual);
    check_dist(s, i, &what, e.dist);
    let pin = level_rows(&a.levels, &s.prediction[i], LevelMetric::Pinball);
    assert_eq!(pin.len(), e.pinball.len(), "{what}: {pin:?}");
    for ((level, value, _), (tau, want)) in pin.iter().zip(&e.pinball) {
        close(&format!("{what} τ"), *level, *tau);
        close(&format!("{what} pinball at {tau}"), *value, *want);
    }
    check_cover(a, i, &what, e.cover);
}

/// The score rows of a run, as (family, entity, t).
fn scored_keys(s: &ScoreBatch) -> BTreeSet<(String, String, i64)> {
    (0..s.len())
        .map(|i| {
            let entity = s.series[i].0.rsplit('|').next().unwrap().to_string();
            (s.producer[i].family.to_string(), entity, s.t[i])
        })
        .collect()
}

fn keys(rows: &[(&str, &str, i64)]) -> BTreeSet<(String, String, i64)> {
    rows.iter()
        .map(|r| (r.0.to_string(), r.1.to_string(), r.2))
        .collect()
}

#[tokio::test]
async fn toy_world_matches_hand_values() {
    let w = toy().await;
    w.run().await.unwrap();
    let a = w.last_score_run();
    assert_eq!(
        a.observations.len(),
        TOY_CELLS.len(),
        "{:?}",
        a.observations
    );
    assert_eq!(
        scored_keys(&a.scores),
        keys(&[
            ("pusher", "A", 101),
            ("pusher", "A", 102),
            ("pusher", "A", 103),
            ("vendor", "B", 101),
            ("ref:zero", "A", 101),
            ("ref:zero", "A", 102),
            ("ref:zero", "A", 103),
            ("ref:zero", "B", 101),
            ("ref:zero", "B", 105),
        ]),
        "A104 is closed (not scored); B105 has no prediction"
    );
    let i = row(&a.scores, "pusher", "A", 102);
    assert_eq!(a.scores.prediction[i], pusher_id(102), "the wire's id");
    let vendor = row(&a.scores, "vendor", "B", 101);
    assert!(a.scores.backfill[vendor], "first seen at pull (§11.1)");
    for e in expected() {
        check_row(&a, &e);
    }
}

/// (check, target, producer, count): ruling 4 adds Concentration once per (target, producer).
type SummaryRow = (u8, Option<String>, Option<String>, u64);

fn summary_row(check: CheckCode, producer: Option<&str>) -> SummaryRow {
    (
        check as u8,
        Some("units".into()),
        producer.map(String::from),
        1,
    )
}

#[tokio::test]
async fn toy_world_findings_and_summary() {
    let w = toy().await;
    w.run().await.unwrap();
    let a = w.last_score_run();
    let s = w.ledger.check_rows(&a.run);
    let mut got: Vec<SummaryRow> = (0..s.check.len())
        .map(|i| {
            let target = s.target[i].as_ref().map(|t| t.0.to_string());
            (
                s.check[i] as u8,
                target,
                s.producer[i].as_deref().map(String::from),
                s.count[i],
            )
        })
        .collect();
    got.sort();
    let mut want = vec![
        summary_row(CheckCode::Closed, None),
        summary_row(CheckCode::Unsettled, None),
        summary_row(CheckCode::LowCoverage, Some("pusher")),
        summary_row(CheckCode::LowCoverage, Some("vendor")),
        summary_row(CheckCode::Concentration, Some("pusher")),
        summary_row(CheckCode::Concentration, Some("vendor")),
    ];
    want.sort();
    assert_eq!(got, want);
    check_detail(&a);
}

/// The `checks` detail: the same rows, Closed and Unsettled with their series and `t`, the
/// producer rows with their value (entity share 1/2; top share 1).
fn check_detail(a: &Appended) {
    let f = &a.findings;
    assert_eq!(f.len(), 6, "{f:?}");
    let at = |code: CheckCode, producer: Option<&str>| {
        let hits: Vec<usize> = (0..f.len())
            .filter(|&i| f.check[i] == code && f.producer[i].as_deref() == producer)
            .collect();
        assert_eq!(hits.len(), 1, "{code:?} {producer:?}: {f:?}");
        hits[0]
    };
    let place = |i: usize| (f.series[i].as_ref().map(|s| s.0.to_string()), f.t[i]);
    let closed = at(CheckCode::Closed, None);
    assert_eq!(place(closed), (Some("toy|units|A".into()), Some(104)));
    let unsettled = at(CheckCode::Unsettled, None);
    assert_eq!(place(unsettled), (Some("toy|units|B".into()), Some(105)));
    for p in ["pusher", "vendor"] {
        close(
            "entity share",
            f.value[at(CheckCode::LowCoverage, Some(p))].unwrap(),
            0.5,
        );
        close(
            "top share",
            f.value[at(CheckCode::Concentration, Some(p))].unwrap(),
            1.0,
        );
    }
}
