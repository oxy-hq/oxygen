//! The port contract over the in-memory fakes, the fakes' own rules, and `RunError`'s retry
//! classes.

use crate::fakes::{
    FakeClock, FakeDefinitions, FakeEffects, FakeLedger, FakeModule, FakeRegistry, FakeSemantic,
    FakeStore,
};
use contract as reads;
use oxy_airdynamic::batch::{KeyedEffect, TargetId};
use oxy_airdynamic::error::KernelError;
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::control::{
    ClaimOutcome, Clock, CompiledWorld, DefinitionStore, EffectSink, ModelIdentity, ModelRegistry,
    ModuleBuild, RunLedger, ScoreJob,
};
use oxy_airdynamic::ports::module::{ModuleCall, WorldContext, WorldModuleRunner};
use oxy_airdynamic::ports::semantic::{Column, RowQuery, SemanticReader, StageRows};
use oxy_airdynamic::ports::store::{AirhouseStore, RunKind, RunRef, SupportBins};
use oxy_airdynamic::rows::{CheckSummary, Finding, FindingBatch, RunRows, ScoreLevels};
use oxy_airdynamic::run_error::RunError;
use oxy_airdynamic::support::{SupportParams, SupportSummary};
use oxy_airdynamic::testkit::{self as contract, LedgerProbe, StoreProbe, WORLD, WS};
use oxy_airdynamic_wire::codes::{CensorKind, CheckCode};
use oxy_airdynamic_wire::world::{GrainDef, Step, WorldDef, parse_world};
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

fn build() -> ModuleBuild {
    ModuleBuild {
        store_key: None,
        id: Arc::from("build-1"),
        schema_hash: [9; 16],
    }
}

fn ledger(clock: &Arc<FakeClock>) -> Arc<FakeLedger> {
    Arc::new(FakeLedger::new(clock.clone(), "rev-1", Some(build())))
}

#[async_trait::async_trait]
impl LedgerProbe for FakeLedger {
    /// Each test has its own ledger, so expiring every lease is expiring `ws`'s.
    async fn stall(&self, _ws: Uuid) {
        self.expire();
    }
    async fn check_rows(&self, run: &RunRef) -> CheckSummary {
        FakeLedger::check_rows(self, run)
    }
    async fn last_written_at(&self, job: &ScoreJob) -> Option<i64> {
        FakeLedger::last_written_at(self, job)
    }
}

#[async_trait::async_trait]
impl StoreProbe for FakeStore {
    async fn put_support(&self, ws: Uuid, world: &str, bins: SupportBins) {
        FakeStore::put_support(self, ws, world, bins);
    }
}

#[tokio::test]
async fn first_seen_reads_first_settled_version() {
    let store = Arc::new(FakeStore::new());
    contract::contract_first_seen_reads_first_settled_version(store, WS).await;
}

#[tokio::test]
async fn uncommitted_rows_are_invisible() {
    let store = Arc::new(FakeStore::new());
    contract::contract_uncommitted_rows_are_invisible(store.clone(), WS).await;
    assert!(
        store.rows_in(&format!("run-b-{WS}")) > 0,
        "the uncommitted run's rows are kept"
    );
    assert_eq!(store.committed_reads(), 3);
}

#[tokio::test]
async fn committed_state_covers_window_keys() {
    contract::contract_committed_state_covers_window_keys(Arc::new(FakeStore::new()), WS).await;
}

#[tokio::test]
async fn newest_version_ties_break_on_written_at() {
    contract::contract_newest_version_ties_break_on_written_at(Arc::new(FakeStore::new()), WS)
        .await;
}

#[tokio::test]
async fn score_dedupe_orders_by_observation_first() {
    contract::contract_score_dedupe_orders_by_observation_first(Arc::new(FakeStore::new()), WS)
        .await;
}

#[tokio::test]
async fn state_at_reads_as_of() {
    reads::contract_state_at_reads_as_of(Arc::new(FakeStore::new()), WS).await;
}

#[tokio::test]
async fn entity_first_t() {
    reads::contract_entity_first_t(Arc::new(FakeStore::new()), WS).await;
}

#[tokio::test]
async fn scored_range_and_retractions() {
    reads::contract_scored_range_and_retractions(Arc::new(FakeStore::new()), WS).await;
}

#[tokio::test]
async fn warehouse_predictions_outside_window() {
    reads::contract_warehouse_predictions_outside_window(Arc::new(FakeStore::new()), WS).await;
}

#[tokio::test]
async fn world_kind_isolation() {
    reads::contract_world_kind_isolation(Arc::new(FakeStore::new()), WS).await;
}

#[tokio::test]
async fn support_newest_per_model_version() {
    let store = Arc::new(FakeStore::new());
    reads::contract_support_newest_per_model_version(store.clone(), &*store, WS).await;
}

#[tokio::test]
async fn claim_is_busy_until_the_lease_expires() {
    let l = ledger(&Arc::new(FakeClock::at(1_000)));
    contract::contract_claim_is_busy_until_the_lease_expires(l.clone(), &*l, WS).await;
}

#[tokio::test]
async fn values_round_trip_bit_exact() {
    contract::contract_values_round_trip_bit_exact(Arc::new(FakeStore::new()), WS).await;
}

#[tokio::test]
async fn every_batch_round_trips() {
    contract::contract_every_batch_round_trips(Arc::new(FakeStore::new()), WS).await;
}

#[tokio::test]
async fn commit_is_idempotent() {
    let store = Arc::new(FakeStore::new());
    contract::contract_commit_is_idempotent(store, WS).await;
}

#[tokio::test]
async fn append_is_idempotent_per_run() {
    let store = Arc::new(FakeStore::new());
    contract::contract_append_is_idempotent_per_run(store.clone(), WS).await;
    let run = contract::run_ref(WS, "run-f2", RunKind::Ingest);
    let mut findings = FindingBatch::default();
    findings.push(Finding {
        check: CheckCode::Leak,
        target: None,
        producer: None,
        series: None,
        t: None,
        count: 1,
        value: None,
    });
    let empty = oxy_airdynamic::batch::ScoreBatch::empty(contract::stamp());
    let (obs, state, dec) = Default::default();
    let (det, act, levels) = (
        Default::default(),
        Default::default(),
        ScoreLevels::default(),
    );
    let rows = RunRows {
        observations: &obs,
        state: &state,
        decisions: &dec,
        predictions: &[],
        scores: &empty,
        levels: &levels,
        findings: &findings,
        detection: &det,
        actions: &act,
    };
    store.append(&run, &rows).await.unwrap();
    store.append(&run, &rows).await.unwrap();
    assert_eq!(
        store.checks("run-f2").len(),
        1,
        "checks appended once per run"
    );
}

#[tokio::test]
async fn registry_ids_are_stable() {
    contract::contract_registry_ids_are_stable(Arc::new(FakeRegistry::default()), WS).await;
}

#[tokio::test]
async fn stalled_run_cannot_advance() {
    let l = ledger(&Arc::new(FakeClock::at(1_000)));
    contract::contract_stalled_run_cannot_advance(l.clone(), &*l, WS).await;
}

#[tokio::test]
async fn unadvanced_stamp_raises_the_floor() {
    let l = ledger(&Arc::new(FakeClock::at(1_000)));
    contract::contract_unadvanced_stamp_raises_the_floor(l.clone(), &*l, WS).await;
}

#[tokio::test]
async fn expired_lease_cannot_advance() {
    let l = ledger(&Arc::new(FakeClock::at(1)));
    contract::contract_expired_lease_cannot_advance(l.clone(), &*l, WS).await;
}

#[tokio::test]
async fn advance_never_moves_backward() {
    contract::contract_advance_never_moves_backward(ledger(&Arc::new(FakeClock::at(1))), WS).await;
}

#[tokio::test]
async fn check_summary_is_idempotent() {
    let l = ledger(&Arc::new(FakeClock::at(1)));
    contract::contract_check_summary_is_idempotent(l.clone(), &*l, WS).await;
}

#[tokio::test]
async fn lease_expires_with_the_clock() {
    let clock = Arc::new(FakeClock::at(0));
    let l = ledger(&clock);
    let first = l.claim(&contract::job(WS)).await.unwrap();
    let ClaimOutcome::Claimed(first) = first else {
        panic!("first claim busy");
    };
    assert_eq!(&*first.run_id, "run-0001");
    clock.set(first.lease_until_us - 1);
    assert!(matches!(
        l.claim(&contract::job(WS)).await.unwrap(),
        ClaimOutcome::Busy { retry_after_us: 1 }
    ));
    clock.advance(1);
    let ClaimOutcome::Claimed(next) = l.claim(&contract::job(WS)).await.unwrap() else {
        panic!("an expired lease stayed held");
    };
    assert_eq!(&*next.run_id, "run-0002");
    assert_eq!(next.revision.as_ref(), "rev-1");
    assert_eq!(next.build, Some(build()));
}

#[test]
fn retryable_classes() {
    let cases: Vec<(RunError, bool)> = vec![
        (KernelError::Param("bad").into(), false),
        (PortError::Unavailable("down".into()).into(), true),
        (PortError::Refused("no".into()).into(), false),
        (PortError::TooMany { got: 2, max: 1 }.into(), false),
        (
            RunError::NotCompiled {
                revision: Arc::from("rev-1"),
            },
            true,
        ),
        (
            RunError::BuildMismatch {
                build: Arc::from("build-1"),
                expected: [1; 16],
                got: [2; 16],
            },
            true,
        ),
        (RunError::Busy { retry_after_us: 5 }, true),
        (RunError::LeaseLost, false),
    ];
    for (e, want) in cases {
        assert_eq!(e.retryable(), want, "{e}");
    }
}

#[test]
fn build_mismatch_names_the_publish_command() {
    let e = RunError::BuildMismatch {
        build: Arc::from("build-1"),
        expected: [0xab; 16],
        got: [0x01; 16],
    };
    let msg = e.to_string();
    assert!(msg.contains("oxyc airdynamic publish"), "{msg}");
    assert!(msg.contains(&"ab".repeat(16)), "{msg}");
}

#[tokio::test]
async fn registry_ids_follow_first_sight() {
    let reg = FakeRegistry::default();
    let id = |p: &str| ModelIdentity {
        world: Arc::from(WORLD),
        producer: Arc::from(p),
        model_version: Arc::from("v1"),
        config_hash: Arc::from(""),
    };
    let first = reg.upsert(WS, &[id("b"), id("a"), id("b")]).await.unwrap();
    assert_eq!(
        first,
        vec![Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(1)]
    );
    let again = reg.upsert(WS, &[id("a"), id("c")]).await.unwrap();
    assert_eq!(again, vec![Uuid::from_u128(2), Uuid::from_u128(3)]);
}

const TOY: &str = r#"
name: toy
module: ./toy.world.ts
stages:
  - name: daily
    grain: { entity: stores.store, time: sales.day, step: day }
    auxiliary: [inventory.on_hand, stores.open]
targets:
  - { name: units, stage: daily, actual: sales.units, support: [0, .inf] }
producers:
  - { name: pusher, source: push, targets: [units] }
  - name: vendor
    source: warehouse
    target: units
    rows: [vf.p90, vf.p10]
    issued_at: vf.issued_at
    model_version: vf.model_version
scoring:
  schedule: "0 5 * * *"
  observation_lag: 1d
  settle_after: 2d
  horizons: [1]
  coverage: [0.8]
"#;

fn toy() -> WorldDef {
    parse_world(TOY).unwrap()
}

#[tokio::test]
async fn definitions_load_by_revision_and_world() {
    let defs = FakeDefinitions::default();
    let world = CompiledWorld {
        def: toy(),
        revision: Arc::from("rev-1"),
        schema_hash: [3; 16],
    };
    defs.insert(WS, world);
    let got = defs.load(WS, "rev-1", "toy").await.unwrap().unwrap();
    assert_eq!(got.schema_hash, [3; 16]);
    assert!(defs.load(WS, "rev-2", "toy").await.unwrap().is_none());
}

#[tokio::test]
async fn effects_are_recorded_per_call() {
    let fx = FakeEffects::default();
    let run = contract::run_ref(WS, "run-0001", RunKind::Score);
    let e = KeyedEffect {
        effect_key: "k1".into(),
        kind: Arc::from("annotate"),
        payload: "{}".into(),
    };
    fx.execute(&run, std::slice::from_ref(&e)).await.unwrap();
    fx.execute(&run, &[]).await.unwrap();
    assert_eq!(
        fx.calls(),
        vec![(run.run_id.clone(), vec![e]), (run.run_id, vec![])]
    );
}

fn grain() -> GrainDef {
    GrainDef {
        entity: "stores.store".into(),
        time: "sales.day".into(),
        step: Step::Day,
        timezone: None,
    }
}

#[tokio::test]
async fn semantic_serves_by_measure_set_and_window() {
    let sem = FakeSemantic::default();
    let rows = StageRows {
        entity: vec![Arc::from("A"), Arc::from("A"), Arc::from("B")],
        t: vec![9, 10, 11],
        columns: BTreeMap::from([(
            "sales.units".to_string(),
            Column::F64(vec![Some(1.0), Some(2.0), None]),
        )]),
    };
    sem.set(&["sales.units", "stores.open"], rows);
    let q = |measures: &[&str]| RowQuery {
        workspace_id: WS,
        revision: Arc::from("rev-1"),
        grain: grain(),
        measures: measures.iter().map(|m| m.to_string()).collect(),
        from: 10,
        to: 11,
    };
    let got = sem.rows(&q(&["stores.open", "sales.units"])).await.unwrap();
    assert_eq!(got.t, vec![10, 11]);
    assert_eq!(
        got.columns["sales.units"],
        Column::F64(vec![Some(2.0), None])
    );
    assert!(sem.rows(&q(&["other"])).await.unwrap().t.is_empty());
    assert_eq!(sem.queries(), 2);
}

fn call<'a>(def: &'a WorldDef, b: &'a ModuleBuild) -> ModuleCall<'a> {
    ModuleCall {
        def,
        build: b,
        cx: WorldContext {
            params: Default::default(),
            stage: Arc::from("daily"),
            seed: 1,
            settled_through: 104,
        },
    }
}

fn day_rows(t: Vec<i64>, columns: BTreeMap<String, Column>) -> StageRows {
    StageRows {
        entity: t.iter().map(|_| Arc::from("A")).collect(),
        t,
        columns,
    }
}

#[tokio::test]
async fn module_observes_by_the_toy_rules() {
    let (def, b) = (toy(), build());
    let units = Column::F64(vec![
        Some(15.0),
        Some(30.0),
        Some(0.0),
        Some(7.0),
        None,
        None,
        None,
    ]);
    let rows = day_rows(
        vec![101, 102, 104, 105, 103, 106, 100],
        BTreeMap::from([("sales.units".into(), units)]),
    );
    let aux_cols = BTreeMap::from([
        (
            "inventory.on_hand".into(),
            Column::F64(vec![
                Some(3.0),
                Some(0.0),
                Some(1.0),
                Some(0.0),
                Some(1.0),
                Some(1.0),
                Some(1.0),
            ]),
        ),
        (
            "stores.open".into(),
            Column::I64(vec![
                Some(1),
                Some(1),
                Some(0),
                Some(1),
                Some(1),
                Some(1),
                Some(0),
            ]),
        ),
    ]);
    let aux = day_rows(vec![101, 102, 104, 105, 103, 106, 100], aux_cols);
    let m = FakeModule;
    let c = call(&def, &b);
    let derived = m.derive(&c, rows.clone()).await.unwrap();
    assert_eq!(derived, rows);
    assert!(m.events(&c, &rows).await.unwrap().is_empty());
    let o = m.observe(&c, &rows, Some(&aux)).await.unwrap();
    use CensorKind::*;
    // t=106 has no value yet and is past settlement, so it is left out.
    // t=100 is closed with no value: a closure, never `missing` (§8.3).
    assert_eq!(
        o.kind,
        vec![Exact, Right, Closed, Unsettled, Missing, Closed]
    );
    assert_eq!(o.lo[..2], [15.0, 30.0]);
    assert_eq!(o.hi[..2], [15.0, f64::INFINITY]);
    assert_eq!((o.lo[3], o.hi[3]), (7.0, f64::INFINITY));
    assert_eq!(o.target, vec![TargetId::from("units"); 6]);
}

#[tokio::test]
async fn module_ingests_levels_by_suffix() {
    let (def, b) = (toy(), build());
    let cols = BTreeMap::from([
        ("vf.p10".into(), Column::F64(vec![Some(10.0), None])),
        ("vf.p90".into(), Column::F64(vec![Some(40.0), Some(1.0)])),
        ("vf.issued_at".into(), Column::I64(vec![Some(77), Some(78)])),
        (
            "vf.model_version".into(),
            Column::Str(vec![Some(Arc::from("m1")), None]),
        ),
    ]);
    let rows = day_rows(vec![101, 102], cols);
    let c = call(&def, &b);
    let got = FakeModule.ingest(&c, "vendor", &rows).await.unwrap();
    assert_eq!(got.levels, vec![0.1, 0.9]);
    assert_eq!(
        got.q,
        vec![10.0, 40.0],
        "the row with a null quantile is skipped"
    );
    assert_eq!(
        (got.issued_at.clone(), got.model_version[0].as_ref()),
        (vec![77], "m1")
    );
    got.check_shape().unwrap();
    assert!(got.features.is_empty(), "the toy stage declares no state");
    let refused = FakeModule.ingest(&c, "pusher", &rows).await;
    assert!(matches!(refused, Err(PortError::Refused(_))));
}

fn bins(producer: &str) -> SupportBins {
    SupportBins {
        producer: Arc::from(producer),
        model_version: Arc::from("v1"),
        features: vec![],
        params: SupportParams {
            bins: 20,
            tail: 0.005,
            n_min: 20,
        },
        summary: SupportSummary {
            feature: vec![],
            bin_lo: vec![],
            bin_hi: vec![],
            count: vec![],
            range_lo: vec![],
            range_hi: vec![],
        },
        pairs: vec![],
        pair_summary: None,
    }
}

#[tokio::test]
async fn store_keeps_support_and_check_detail() {
    let store = FakeStore::new();
    store.put_support(WS, WORLD, bins("pusher"));
    store.put_support(WS, WORLD, bins("vendor"));
    let mut refit = bins("vendor");
    refit.params.bins = 30;
    store.put_support(WS, WORLD, refit);
    let got = store
        .support(WS, WORLD, &[Arc::from("vendor")])
        .await
        .unwrap();
    assert_eq!(
        got.iter()
            .map(|b| (&*b.producer, b.params.bins))
            .collect::<Vec<_>>(),
        [("vendor", 30)],
        "the newest bins per (producer, model version)"
    );
    let all = store.committed(&contract::scope_all(WS)).await.unwrap();
    assert_eq!(
        all.support
            .iter()
            .map(|b| (&*b.producer, b.params.bins))
            .collect::<Vec<_>>(),
        [("pusher", 20), ("vendor", 30)]
    );

    let mut findings = FindingBatch::default();
    findings.push(Finding {
        check: CheckCode::Closed,
        target: Some(TargetId::from("units")),
        producer: None,
        series: None,
        t: Some(104),
        count: 1,
        value: None,
    });
    let run = contract::run_ref(WS, "run-0001", RunKind::Score);
    let empty = oxy_airdynamic::batch::ScoreBatch::empty(contract::stamp());
    let (obs, state, dec) = Default::default();
    let (det, act, levels) = (
        Default::default(),
        Default::default(),
        ScoreLevels::default(),
    );
    let rows = RunRows {
        observations: &obs,
        state: &state,
        decisions: &dec,
        predictions: &[],
        scores: &empty,
        levels: &levels,
        findings: &findings,
        detection: &det,
        actions: &act,
    };
    store.append(&run, &rows).await.unwrap();
    assert_eq!(store.checks("run-0001").t, vec![Some(104)]);
    assert_eq!(store.rows_in("run-0001"), 1);
}

#[test]
fn fake_clock_is_settable() {
    let c = FakeClock::default();
    c.set(10);
    c.advance(5);
    assert_eq!(c.now_us(), 15);
}
