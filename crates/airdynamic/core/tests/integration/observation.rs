//! L1, observation (design §11.2 step 4): settlement, the `obs_version` drop, first-seen
//! targets, state, events and warehouse decisions, over the fakes.

use crate::fakes::{
    FakeClock, FakeDefinitions, FakeEffects, FakeLedger, FakeModule, FakeRegistry, FakeSemantic,
    FakeStore,
};
use oxy_airdynamic::batch::{
    ActionBatch, DecisionBatch, DetectionBatch, EventBatch, FeatureId, ObservationBatch, RunStamp,
    ScoreBatch, SeriesKey, TargetId,
};
use oxy_airdynamic::observation::{L1Call, L1Out, observe};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::Ports;
use oxy_airdynamic::ports::control::{CompiledWorld, ModuleBuild};
use oxy_airdynamic::ports::module::{ModuleCall, ObservedRows, WorldModuleRunner};
use oxy_airdynamic::ports::semantic::{Column, StageRows};
use oxy_airdynamic::ports::store::{
    AirhouseStore, CommitInfo, Prior, ReadScope, RunKind, RunRef, Window,
};
use oxy_airdynamic::rows::{ProducerRows, RunRows, ScoreLevels};
use oxy_airdynamic_wire::codes::{CensorKind, CheckCode, PredictionSource, WorldKind};
use oxy_airdynamic_wire::ids::obs_version;
use oxy_airdynamic_wire::world::parse_world;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use uuid::Uuid;

const SHOP: &str = r#"
name: shop
module: ./shop.world.ts
stages:
  - name: daily
    grain: { entity: stores.store, time: sales.day, step: day }
    state: [inv.on_hand]
    action: [po.order]
    auxiliary: [stores.open]
    group: stores.region
  - name: asks
    grain: { entity: stores.store, time: sales.day, step: day }
targets:
  - { name: units, stage: daily, actual: sales.units, support: [0, .inf], value_weight: items.margin }
  - { name: requested, stage: asks, actual: po.requested, support: [0, .inf], first_seen: true }
producers:
  - name: vendor
    source: warehouse
    target: units
    rows: [vf.p50]
    issued_at: vf.issued_at
    model_version: vf.model_version
    available_lag: { inv.on_hand: 6h }
decisions:
  source: warehouse
  recommended: po.recommended
  taken: po.order
  policy_version: po.policy
scoring:
  schedule: "0 5 * * *"
  observation_lag: 1d
  settle_after: 2d
  horizons: [1]
  coverage: [0.8]
"#;

mod bounds;
mod untrusted_rows;

const WS: Uuid = Uuid::from_u128(0xB8);
const DAY_US: i64 = 86_400_000_000;
const HOUR_US: i64 = 3_600_000_000;
/// 2026-03-07, in days since the epoch (UTC).
const D: i64 = 20_519;
/// Day `D + 3` at 06:00 UTC.
const NOW: i64 = (D + 3) * DAY_US + 6 * HOUR_US;
const MAIN: [&str; 5] = [
    "inv.on_hand",
    "po.order",
    "sales.units",
    "items.margin",
    "stores.region",
];
const AUX: [&str; 1] = ["stores.open"];
const ASKS: [&str; 1] = ["po.requested"];
const DECISIONS: [&str; 3] = ["po.recommended", "po.order", "po.policy"];

fn world() -> CompiledWorld {
    CompiledWorld {
        def: parse_world(SHOP).unwrap(),
        revision: Arc::from("rev-1"),
        schema_hash: [0; 16],
    }
}

fn build() -> ModuleBuild {
    ModuleBuild {
        store_key: None,
        id: Arc::from("build-1"),
        schema_hash: [0; 16],
    }
}

/// `[from, to]`, settled through `settled`.
fn window(from: i64, to: i64, settled: i64) -> Window {
    Window {
        from,
        to,
        settled_through: settled,
    }
}

/// The window every test uses unless it says otherwise: `[D − 2, D + 1]`, settled through `D`.
fn default_window() -> Window {
    window(D - 2, D + 1, D)
}

fn ports(semantic: Arc<FakeSemantic>, module: Arc<dyn WorldModuleRunner>) -> Ports {
    ports_over(semantic, module, Arc::new(FakeStore::new()))
}

fn ports_over(
    semantic: Arc<FakeSemantic>,
    module: Arc<dyn WorldModuleRunner>,
    store: Arc<FakeStore>,
) -> Ports {
    let clock = Arc::new(FakeClock::at(NOW));
    Ports {
        store,
        semantic,
        module,
        definitions: Arc::new(FakeDefinitions::default()),
        ledger: Arc::new(FakeLedger::new(clock.clone(), "rev-1", Some(build()))),
        effects: Arc::new(FakeEffects::default()),
        registry: Arc::new(FakeRegistry::default()),
        clock,
    }
}

async fn run(p: &Ports, w: &Window, prior: &Prior) -> L1Out {
    run_at(p, w, prior, NOW).await
}

async fn run_at(p: &Ports, w: &Window, prior: &Prior, now_us: i64) -> L1Out {
    let (def, b) = (world(), build());
    let c = L1Call {
        params: &Default::default(),
        workspace_id: WS,
        world: &def,
        build: &b,
        window: w,
        prior,
        now_us,
    };
    observe(p, &c).await.unwrap()
}

/// One `daily` row: `units` (None: null), `on_hand` 5, `order` 3, margin 2, region `west`.
#[derive(Clone, Copy)]
struct Day {
    entity: &'static str,
    t: i64,
    units: Option<f64>,
    on_hand: f64,
}

fn day(entity: &'static str, t: i64, units: Option<f64>) -> Day {
    Day {
        entity,
        t,
        units,
        on_hand: 5.0,
    }
}

fn f64s(v: impl Iterator<Item = Option<f64>>) -> Column {
    Column::F64(v.collect())
}

fn stage_rows(ds: &[Day], cols: Vec<(&str, Column)>) -> StageRows {
    StageRows {
        entity: ds.iter().map(|d| Arc::from(d.entity)).collect(),
        t: ds.iter().map(|d| d.t).collect(),
        columns: cols.into_iter().map(|(k, c)| (k.to_string(), c)).collect(),
    }
}

fn daily(ds: &[Day]) -> StageRows {
    let n = ds.len();
    stage_rows(
        ds,
        vec![
            ("inv.on_hand", f64s(ds.iter().map(|d| Some(d.on_hand)))),
            ("po.order", f64s((0..n).map(|_| Some(3.0)))),
            ("sales.units", f64s(ds.iter().map(|d| d.units))),
            ("items.margin", f64s((0..n).map(|_| Some(2.0)))),
            (
                "stores.region",
                Column::Str((0..n).map(|_| Some(Arc::from("west"))).collect()),
            ),
        ],
    )
}

/// `stores.open` per row.
fn aux(ds: &[Day], open: &[f64]) -> StageRows {
    stage_rows(
        ds,
        vec![("stores.open", f64s(open.iter().map(|&o| Some(o))))],
    )
}

fn asks(ds: &[Day]) -> StageRows {
    stage_rows(ds, vec![("po.requested", f64s(ds.iter().map(|d| d.units)))])
}

fn semantic_with(ds: &[Day]) -> Arc<FakeSemantic> {
    let s = Arc::new(FakeSemantic::default());
    s.set(&MAIN, daily(ds));
    s
}

fn fake() -> Arc<dyn WorldModuleRunner> {
    Arc::new(FakeModule)
}

fn units(entity: &str) -> SeriesKey {
    SeriesKey::new("shop", "units", entity)
}

/// `out`'s observations as the prior of the next run.
fn prior_of(out: &L1Out) -> Prior {
    Prior {
        observations: out.observations.clone(),
        state: out.state.clone(),
        decisions: out.decisions.clone(),
        ..Prior::default()
    }
}

/// (check, series, t, count) of every finding with `check`.
fn found(o: &L1Out, check: CheckCode) -> Vec<(Option<SeriesKey>, Option<i64>, u64)> {
    let f = &o.findings;
    (0..f.len())
        .filter(|&i| f.check[i] == check)
        .map(|i| (f.series[i].clone(), f.t[i], f.count[i]))
        .collect()
}

fn obs_rows(o: &ObservationBatch) -> Vec<(SeriesKey, i64, f64, f64, CensorKind)> {
    (0..o.len())
        .map(|i| (o.series[i].clone(), o.t[i], o.lo[i], o.hi[i], o.kind[i]))
        .collect()
}

const INF: f64 = f64::INFINITY;

#[tokio::test]
async fn first_run_observes_and_stamps() {
    let p = ports(
        semantic_with(&[day("A", D - 1, Some(4.0)), day("A", D, Some(6.0))]),
        fake(),
    );
    let out = run(&p, &default_window(), &Prior::default()).await;
    let o = &out.observations;
    o.check_shape().unwrap();
    assert_eq!(
        obs_rows(o),
        vec![
            (units("A"), D - 1, 4.0, 4.0, CensorKind::Exact),
            (units("A"), D, 6.0, 6.0, CensorKind::Exact),
        ]
    );
    assert_eq!(o.target, vec![TargetId::from("units"); 2]);
    assert_eq!(o.observed_at, vec![NOW; 2]);
    assert_eq!(
        o.obs_version,
        vec![
            obs_version(4.0, 4.0, CensorKind::Exact),
            obs_version(6.0, 6.0, CensorKind::Exact)
        ]
    );
    assert_eq!(out.earliest_changed, Some(D - 1));
    assert!(out.findings.is_empty());
}

#[tokio::test]
async fn unchanged_version_is_dropped() {
    let p = ports(
        semantic_with(&[day("A", D - 1, Some(4.0)), day("A", D, Some(6.0))]),
        fake(),
    );
    let first = run(&p, &default_window(), &Prior::default()).await;
    assert_eq!(first.observations.len(), 2);
    assert!(!first.state.is_empty());

    let again = run(&p, &default_window(), &prior_of(&first)).await;
    assert!(
        again.observations.is_empty(),
        "same obs_version, no new row"
    );
    assert_eq!(again.earliest_changed, None);
    assert!(again.state.is_empty(), "unchanged state is not re-appended");
    assert!(
        again.decisions.is_empty(),
        "an unchanged decision is not re-appended"
    );
}

#[tokio::test]
async fn settling_counts_as_change() {
    let sem = semantic_with(&[day("A", D, Some(5.0)), day("A", D + 1, Some(8.0))]);
    let p = ports(sem.clone(), fake());
    let first = run(&p, &default_window(), &Prior::default()).await;
    assert_eq!(
        obs_rows(&first.observations),
        vec![
            (units("A"), D, 5.0, 5.0, CensorKind::Exact),
            (units("A"), D + 1, 8.0, INF, CensorKind::Unsettled),
        ]
    );

    // A day later: D + 1 settles at 11; D is fetched unchanged.
    sem.set(
        &MAIN,
        daily(&[day("A", D, Some(5.0)), day("A", D + 1, Some(11.0))]),
    );
    let later = run_at(
        &p,
        &window(D - 1, D + 2, D + 1),
        &prior_of(&first),
        NOW + DAY_US,
    )
    .await;
    assert_eq!(
        obs_rows(&later.observations),
        vec![(units("A"), D + 1, 11.0, 11.0, CensorKind::Exact)]
    );
    assert_eq!(later.observations.observed_at, vec![NOW + DAY_US]);
    assert_eq!(later.earliest_changed, Some(D + 1));
    assert!(found(&later, CheckCode::MutatedFirstSeen).is_empty());
}

/// A module whose `observe` returns fixed rows; every other export is [`FakeModule`]'s.
struct Scripted(ObservedRows);

#[async_trait::async_trait]
impl WorldModuleRunner for Scripted {
    async fn derive(&self, c: &ModuleCall<'_>, rows: StageRows) -> Result<StageRows, PortError> {
        FakeModule.derive(c, rows).await
    }
    async fn observe(
        &self,
        c: &ModuleCall<'_>,
        _: &StageRows,
        _: Option<&StageRows>,
    ) -> Result<ObservedRows, PortError> {
        Ok(if &*c.cx.stage == "daily" {
            self.0.clone()
        } else {
            ObservedRows::default()
        })
    }
    async fn events(&self, c: &ModuleCall<'_>, rows: &StageRows) -> Result<EventBatch, PortError> {
        FakeModule.events(c, rows).await
    }
    async fn ingest(
        &self,
        c: &ModuleCall<'_>,
        producer: &str,
        rows: &StageRows,
    ) -> Result<ProducerRows, PortError> {
        FakeModule.ingest(c, producer, rows).await
    }
}

fn scripted(rows: &[(&str, i64, f64, f64, CensorKind)]) -> ObservedRows {
    ObservedRows {
        entity: rows.iter().map(|r| Arc::from(r.0)).collect(),
        target: rows.iter().map(|_| TargetId::from("units")).collect(),
        t: rows.iter().map(|r| r.1).collect(),
        lo: rows.iter().map(|r| r.2).collect(),
        hi: rows.iter().map(|r| r.3).collect(),
        kind: rows.iter().map(|r| r.4).collect(),
    }
}

#[tokio::test]
async fn after_settled_not_unsettled_is_refused() {
    let module = Scripted(scripted(&[
        ("A", D, 5.0, 5.0, CensorKind::Exact),
        ("A", D + 1, 7.0, 7.0, CensorKind::Exact),
        ("B", D + 1, 7.0, INF, CensorKind::Unsettled),
    ]));
    let p = ports(semantic_with(&[day("A", D, Some(5.0))]), Arc::new(module));
    let out = run(&p, &default_window(), &Prior::default()).await;
    assert_eq!(
        obs_rows(&out.observations),
        vec![
            (units("A"), D, 5.0, 5.0, CensorKind::Exact),
            (units("B"), D + 1, 7.0, INF, CensorKind::Unsettled),
        ]
    );
    assert_eq!(
        found(&out, CheckCode::AfterSettled),
        vec![(Some(units("A")), Some(D + 1), 1)]
    );
}

#[tokio::test]
async fn invalid_rows_are_dropped() {
    let module = Scripted(scripted(&[
        ("A", D - 1, f64::NAN, 1.0, CensorKind::Exact),
        ("A", D, 9.0, 3.0, CensorKind::Interval),
        ("B", D, -2.0, -1.0, CensorKind::Exact),
        ("C", D, 4.0, 4.0, CensorKind::Exact),
    ]));
    let p = ports(semantic_with(&[day("A", D, Some(5.0))]), Arc::new(module));
    let out = run(&p, &default_window(), &Prior::default()).await;
    assert_eq!(
        obs_rows(&out.observations),
        vec![(units("C"), D, 4.0, 4.0, CensorKind::Exact)]
    );
    assert_eq!(
        found(&out, CheckCode::InvalidRow),
        vec![
            (Some(units("A")), Some(D - 1), 1),
            (Some(units("A")), Some(D), 1),
            (Some(units("B")), Some(D), 1),
        ]
    );
    assert_eq!(out.earliest_changed, Some(D));
}

#[tokio::test]
async fn first_seen_target_keeps_first() {
    let requested = SeriesKey::new("shop", "requested", "A");
    let sem = semantic_with(&[day("A", D, Some(1.0))]);
    sem.set(
        &ASKS,
        asks(&[day("A", D - 1, Some(10.0)), day("A", D + 1, Some(4.0))]),
    );
    let p = ports(sem.clone(), fake());
    let first = run(&p, &default_window(), &Prior::default()).await;
    let kept: Vec<_> = obs_rows(&first.observations)
        .into_iter()
        .filter(|r| r.0 == requested)
        .collect();
    assert_eq!(
        kept,
        vec![
            (requested.clone(), D - 1, 10.0, 10.0, CensorKind::Exact),
            (requested.clone(), D + 1, 4.0, INF, CensorKind::Unsettled),
        ]
    );

    // The settled request is overwritten to 12 (a mutation); the unsettled one settles at 6
    // (not a mutation).
    sem.set(
        &ASKS,
        asks(&[day("A", D - 1, Some(12.0)), day("A", D + 1, Some(6.0))]),
    );
    let later = run_at(
        &p,
        &window(D - 1, D + 2, D + 1),
        &prior_of(&first),
        NOW + DAY_US,
    )
    .await;
    let kept: Vec<_> = obs_rows(&later.observations)
        .into_iter()
        .filter(|r| r.0 == requested)
        .collect();
    assert_eq!(
        kept,
        vec![
            (requested.clone(), D - 1, 12.0, 12.0, CensorKind::Exact),
            (requested.clone(), D + 1, 6.0, 6.0, CensorKind::Exact),
        ],
        "every version is kept (§8.1)"
    );
    assert_eq!(
        found(&later, CheckCode::MutatedFirstSeen),
        vec![(Some(requested), Some(D - 1), 1)],
        "settling is not a mutation"
    );
}

#[tokio::test]
async fn closed_and_missing_counted() {
    let ds = [
        day("A", D - 1, Some(4.0)),
        day("B", D - 1, None),
        day("C", D - 1, Some(2.0)),
        day("C", D + 1, Some(3.0)),
    ];
    let sem = semantic_with(&ds);
    sem.set(&AUX, aux(&ds, &[0.0, 1.0, 1.0, 1.0]));
    let p = ports(sem, fake());
    let out = run(&p, &default_window(), &Prior::default()).await;
    assert_eq!(
        obs_rows(&out.observations),
        vec![
            (units("A"), D - 1, -INF, INF, CensorKind::Closed),
            (units("B"), D - 1, -INF, INF, CensorKind::Missing),
            (units("C"), D - 1, 2.0, 2.0, CensorKind::Exact),
            (units("C"), D + 1, 3.0, INF, CensorKind::Unsettled),
        ]
    );
    assert_eq!(
        found(&out, CheckCode::Closed),
        vec![(Some(units("A")), Some(D - 1), 1)]
    );
    assert_eq!(
        found(&out, CheckCode::Missing),
        vec![(Some(units("B")), Some(D - 1), 1)]
    );
    assert_eq!(
        found(&out, CheckCode::Unsettled),
        vec![(Some(units("C")), Some(D + 1), 1)]
    );
    let f = &out.findings;
    assert!((0..f.len()).all(|i| f.target[i] == Some(TargetId::from("units"))));

    // A rerun counts the window again, though it appends no observation.
    let again = run(&p, &default_window(), &prior_of(&out)).await;
    assert!(again.observations.is_empty());
    assert_eq!(again.findings.len(), 3);
}

/// Counts every export call, delegating to [`FakeModule`].
#[derive(Default)]
struct Counting {
    derive: AtomicUsize,
    observe: AtomicUsize,
    events: AtomicUsize,
    ingest: AtomicUsize,
    rows_seen: AtomicUsize,
}

#[async_trait::async_trait]
impl WorldModuleRunner for Counting {
    async fn derive(&self, c: &ModuleCall<'_>, rows: StageRows) -> Result<StageRows, PortError> {
        self.derive.fetch_add(1, Ordering::SeqCst);
        FakeModule.derive(c, rows).await
    }
    async fn observe(
        &self,
        c: &ModuleCall<'_>,
        rows: &StageRows,
        aux: Option<&StageRows>,
    ) -> Result<ObservedRows, PortError> {
        self.observe.fetch_add(1, Ordering::SeqCst);
        self.rows_seen.fetch_add(rows.t.len(), Ordering::SeqCst);
        FakeModule.observe(c, rows, aux).await
    }
    async fn events(&self, c: &ModuleCall<'_>, rows: &StageRows) -> Result<EventBatch, PortError> {
        self.events.fetch_add(1, Ordering::SeqCst);
        FakeModule.events(c, rows).await
    }
    async fn ingest(
        &self,
        c: &ModuleCall<'_>,
        producer: &str,
        rows: &StageRows,
    ) -> Result<ProducerRows, PortError> {
        self.ingest.fetch_add(1, Ordering::SeqCst);
        FakeModule.ingest(c, producer, rows).await
    }
}

#[tokio::test]
async fn module_sees_one_call_per_export_per_stage() {
    let ds: Vec<Day> = ["A", "B", "C"]
        .into_iter()
        .flat_map(|e| (D - 2..=D).map(move |t| day(e, t, Some(1.0))))
        .collect();
    let sem = semantic_with(&ds);
    sem.set(&AUX, aux(&ds, &vec![1.0; ds.len()]));
    sem.set(&ASKS, asks(&ds));
    let module = Arc::new(Counting::default());
    let p = ports(sem.clone(), module.clone());
    let out = run(&p, &default_window(), &Prior::default()).await;
    assert_eq!(out.observations.len(), 18, "9 rows per stage, two stages");
    let calls = |a: &AtomicUsize| a.load(Ordering::SeqCst);
    assert_eq!(calls(&module.derive), 2);
    assert_eq!(calls(&module.observe), 2);
    assert_eq!(calls(&module.events), 2);
    assert_eq!(calls(&module.ingest), 0, "ingest is the pull's (L2)");
    assert_eq!(
        calls(&module.rows_seen),
        18,
        "each stage's rows in one batch"
    );
    // daily: main and auxiliary; asks: main only; plus one decisions query.
    assert_eq!(sem.queries(), 4);
}

#[tokio::test]
async fn empty_window_is_empty() {
    let sem = semantic_with(&[day("A", D, Some(1.0))]);
    let module = Arc::new(Counting::default());
    let p = ports(sem.clone(), module.clone());
    let out = run(&p, &window(D + 1, D, D), &Prior::default()).await;
    assert!(out.observations.is_empty() && out.state.is_empty() && out.events.is_empty());
    assert!(out.decisions.is_empty() && out.findings.is_empty());
    assert!(out.weights.is_empty() && out.groups.is_empty());
    assert_eq!(out.earliest_changed, None);
    assert_eq!(sem.queries(), 0, "no rows call");
    assert_eq!(module.observe.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn state_is_long_with_lagged_availability() {
    let p = ports(semantic_with(&[day("A", D - 1, Some(4.0))]), fake());
    let out = run(&p, &default_window(), &Prior::default()).await;
    let s = &out.state;
    s.check_shape().unwrap();
    let rows: BTreeMap<FeatureId, (SeriesKey, i64, f64, i64)> = (0..s.len())
        .map(|i| {
            let v = (s.series[i].clone(), s.t[i], s.value[i], s.available_at[i]);
            (s.feature[i].clone(), v)
        })
        .collect();
    assert_eq!(s.len(), 2, "on_hand and order; never the target or a Str");
    // `inv.on_hand` declares a 6h lag: available at the start of D plus 6h, before now.
    assert_eq!(
        rows[&FeatureId::from("inv.on_hand")],
        (units("A"), D - 1, 5.0, D * DAY_US + 6 * HOUR_US)
    );
    // `po.order` declares none: first seen now.
    assert_eq!(
        rows[&FeatureId::from("po.order")],
        (units("A"), D - 1, 3.0, NOW)
    );

    // A restated value is re-appended, keeping its first availability.
    let prior = prior_of(&out);
    let sem = Arc::new(FakeSemantic::default());
    let mut changed = day("A", D - 1, Some(4.0));
    changed.on_hand = 9.0;
    sem.set(&MAIN, daily(&[changed]));
    let p = ports(sem, fake());
    let later = run_at(&p, &default_window(), &prior, NOW + DAY_US).await;
    let s = &later.state;
    assert_eq!(s.feature, vec![FeatureId::from("inv.on_hand")]);
    assert_eq!(
        (s.value[0], s.available_at[0]),
        (9.0, D * DAY_US + 6 * HOUR_US)
    );
}

#[tokio::test]
async fn weights_and_groups_cover_every_fetched_row() {
    let p = ports(
        semantic_with(&[day("A", D - 1, Some(4.0)), day("B", D, Some(2.0))]),
        fake(),
    );
    let first = run(&p, &default_window(), &Prior::default()).await;
    let again = run(&p, &default_window(), &prior_of(&first)).await;
    assert!(again.observations.is_empty());
    for out in [&first, &again] {
        let w: Vec<_> = out.weights.iter().map(|(k, v)| (k.clone(), *v)).collect();
        assert_eq!(w, vec![((units("A"), D - 1), 2.0), ((units("B"), D), 2.0)]);
        let g: Vec<_> = out
            .groups
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string()))
            .collect();
        assert_eq!(
            g,
            vec![
                ((units("A"), D - 1), "west".to_string()),
                ((units("B"), D), "west".to_string())
            ]
        );
    }
}

fn decision_rows(taken: f64) -> StageRows {
    let d = [day("A", D, None)];
    stage_rows(
        &d,
        vec![
            ("po.recommended", f64s([Some(10.0)].into_iter())),
            ("po.order", f64s([Some(taken)].into_iter())),
            ("po.policy", Column::Str(vec![Some(Arc::from("p1"))])),
        ],
    )
}

#[tokio::test]
async fn warehouse_decision_overwrite_is_flagged() {
    let sem = semantic_with(&[day("A", D, Some(1.0))]);
    sem.set(&DECISIONS, decision_rows(10.0));
    let p = ports(sem.clone(), fake());
    let first = run(&p, &default_window(), &Prior::default()).await;
    let d: &DecisionBatch = &first.decisions;
    d.check_shape().unwrap();
    assert_eq!(d.series, vec![units("A")]);
    assert_eq!(d.action, vec![FeatureId::from("po.order")]);
    assert_eq!((d.t.clone(), d.taken.clone()), (vec![D], vec![10.0]));
    assert_eq!(d.recommended, vec![Some(10.0)]);
    assert_eq!(d.policy_version, vec![Arc::<str>::from("p1")]);
    assert_eq!(
        (d.first_seen.clone(), d.mutated.clone()),
        (vec![true], vec![false])
    );
    assert!(found(&first, CheckCode::MutatedDecision).is_empty());

    sem.set(&DECISIONS, decision_rows(12.0));
    let later = run_at(&p, &default_window(), &prior_of(&first), NOW + HOUR_US).await;
    let d = &later.decisions;
    assert_eq!(
        d.taken,
        vec![12.0],
        "the new version is appended; the first is kept"
    );
    assert_eq!(d.recorded_at, vec![NOW + HOUR_US]);
    assert_eq!(
        (d.first_seen.clone(), d.mutated.clone()),
        (vec![false], vec![true])
    );
    assert_eq!(
        found(&later, CheckCode::MutatedDecision),
        vec![(Some(units("A")), Some(D), 1)]
    );
}

#[tokio::test]
async fn module_seed_is_per_stage_and_window() {
    use oxy_airdynamic::ports::module::module_seed;
    assert_eq!(
        module_seed("shop", "daily", D),
        module_seed("shop", "daily", D)
    );
    assert_ne!(
        module_seed("shop", "daily", D),
        module_seed("shop", "asks", D)
    );
    assert_ne!(
        module_seed("shop", "daily", D),
        module_seed("shop", "daily", D + 1)
    );
}

#[tokio::test]
async fn duplicate_rows_collapse_or_are_refused() {
    let module = Scripted(scripted(&[
        ("A", D, 5.0, 5.0, CensorKind::Exact),
        ("A", D, 5.0, 5.0, CensorKind::Exact),
        ("B", D, 5.0, 5.0, CensorKind::Exact),
        ("B", D, 6.0, 6.0, CensorKind::Exact),
        ("C", D, 1.0, 1.0, CensorKind::Exact),
    ]));
    let p = ports(semantic_with(&[day("A", D, Some(5.0))]), Arc::new(module));
    let out = run(&p, &default_window(), &Prior::default()).await;
    assert_eq!(
        obs_rows(&out.observations),
        vec![
            (units("A"), D, 5.0, 5.0, CensorKind::Exact),
            (units("C"), D, 1.0, 1.0, CensorKind::Exact),
        ],
        "bit-identical rows collapse to one; differing rows of one key are all refused"
    );
    assert_eq!(
        found(&out, CheckCode::InvalidRow),
        vec![
            (Some(units("B")), Some(D), 1),
            (Some(units("B")), Some(D), 1)
        ]
    );
}

fn read_scope(w: &Window) -> ReadScope {
    ReadScope {
        workspace_id: WS,
        world: Arc::from("shop"),
        world_kind: WorldKind::Real,
        window: *w,
        obs_from: w.from,
        // Empty: only the window rule of `committed` can return the state.
        warehouse_issued_from_us: 0,
        warehouse_issued_to_us: 0,
        first_seen: vec![TargetId::from("requested")],
    }
}

/// Appends and commits `out` as a score run written at `at`.
async fn commit_out(store: &FakeStore, out: &L1Out, run_id: &str, at: i64) {
    let stamp = RunStamp {
        revision: "rev-1".into(),
        module_build: "build-1".into(),
        kernel: Arc::from("test"),
        world_kind: WorldKind::Real,
    };
    let run = RunRef {
        run_id: Arc::from(run_id),
        kind: RunKind::Score,
        workspace_id: WS,
        world: Arc::from("shop"),
        stamp: stamp.clone(),
        source: PredictionSource::Warehouse,
        written_at_us: at,
        grain: None,
    };
    let (scores, levels) = (ScoreBatch::empty(stamp), ScoreLevels::default());
    let (detection, actions) = (DetectionBatch::default(), ActionBatch::default());
    let rows = RunRows {
        observations: &out.observations,
        state: &out.state,
        decisions: &out.decisions,
        predictions: &[],
        scores: &scores,
        levels: &levels,
        findings: &out.findings,
        detection: &detection,
        actions: &actions,
    };
    store.append(&run, &rows).await.unwrap();
    let info = CommitInfo {
        watermark: None,
        committed_at_us: at,
    };
    store.commit(&run, &info).await.unwrap();
}

#[tokio::test]
async fn rerun_over_the_committed_read_appends_no_state() {
    let store = Arc::new(FakeStore::new());
    let sem = semantic_with(&[day("A", D - 1, Some(4.0))]);
    let p = ports_over(sem.clone(), fake(), store.clone());
    let w = default_window();
    let first = run(&p, &w, &Prior::default()).await;
    assert_eq!(first.state.len(), 2);
    commit_out(&store, &first, "run-1", NOW).await;

    let prior = store.committed(&read_scope(&w)).await.unwrap();
    let again = run(&p, &w, &prior).await;
    assert!(again.observations.is_empty());
    assert!(again.state.is_empty(), "committed state is not re-appended");

    // A restated value keeps its first availability, through the real read.
    let mut changed = day("A", D - 1, Some(4.0));
    changed.on_hand = 9.0;
    sem.set(&MAIN, daily(&[changed]));
    let restated = run_at(&p, &w, &prior, NOW + DAY_US).await;
    let first_at = D * DAY_US + 6 * HOUR_US;
    assert_eq!(restated.state.feature, vec![FeatureId::from("inv.on_hand")]);
    assert_eq!(restated.state.available_at, vec![first_at]);
    commit_out(&store, &restated, "run-2", NOW + DAY_US).await;

    let prior = store.committed(&read_scope(&w)).await.unwrap();
    let s = &prior.state;
    let mut rows: Vec<(FeatureId, f64, i64)> = (0..s.len())
        .map(|i| (s.feature[i].clone(), s.value[i], s.available_at[i]))
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        rows,
        vec![
            (FeatureId::from("inv.on_hand"), 9.0, first_at),
            (FeatureId::from("po.order"), 3.0, NOW),
        ],
        "one row per key, the newest version"
    );
    let later = run_at(&p, &w, &prior, NOW + 2 * DAY_US).await;
    assert!(later.state.is_empty());
}

/// Through the real read, a mutated `first_seen` key comes back at its newest version and, in
/// `first_settled`, its first settled one, and L1 dedupes against the newest: a third run that
/// fetches the mutated value again appends nothing and flags nothing, while scoring still sees
/// the first.
#[tokio::test]
async fn first_seen_mutation_is_not_reappended_through_the_committed_read() {
    let store = Arc::new(FakeStore::new());
    let requested = SeriesKey::new("shop", "requested", "A");
    let sem = semantic_with(&[day("A", D, Some(1.0))]);
    sem.set(&ASKS, asks(&[day("A", D - 1, Some(10.0))]));
    let p = ports_over(sem.clone(), fake(), store.clone());
    let w = default_window();
    let first = run(&p, &w, &Prior::default()).await;
    commit_out(&store, &first, "run-1", NOW).await;

    sem.set(&ASKS, asks(&[day("A", D - 1, Some(12.0))]));
    let prior = store.committed(&read_scope(&w)).await.unwrap();
    let mutated = run_at(&p, &w, &prior, NOW + 1).await;
    assert_eq!(found(&mutated, CheckCode::MutatedFirstSeen).len(), 1);
    commit_out(&store, &mutated, "run-2", NOW + 1).await;

    let prior = store.committed(&read_scope(&w)).await.unwrap();
    let lo = |b: &ObservationBatch| -> Vec<f64> {
        (0..b.len())
            .filter(|&i| b.series[i] == requested)
            .map(|i| b.lo[i])
            .collect()
    };
    assert_eq!(lo(&prior.observations), vec![12.0], "the newest");
    assert_eq!(lo(&prior.first_settled), vec![10.0], "the first settled");
    let again = run_at(&p, &w, &prior, NOW + 2).await;
    assert!(
        !again.observations.series.contains(&requested),
        "the mutated version is not re-appended"
    );
    assert!(found(&again, CheckCode::MutatedFirstSeen).is_empty());
}
