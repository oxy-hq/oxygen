//! The writer's I/O half and the warehouse pull (design §11.1), over the fakes.

use super::{
    D, DAY_US, HOUR_US, LIVE_NOW, PRICE, SHOP, STOCK, bins_for, next_day, row, rows, stamped, world,
};
use crate::fakes::{
    FakeClock, FakeDefinitions, FakeEffects, FakeLedger, FakeModule, FakeRegistry, FakeSemantic,
    FakeStore,
};
use oxy_airdynamic::batch::{EventBatch, FeatureId, SeriesKey, StateBatch};
use oxy_airdynamic::checks::decision_mutations;
use oxy_airdynamic::error::{IssueCode, RowIssue};
use oxy_airdynamic::ports::control::{CompiledWorld, ModuleBuild};
use oxy_airdynamic::ports::module::{ModuleCall, ObservedRows, WorldModuleRunner};
use oxy_airdynamic::ports::semantic::{Column, StageRows};
use oxy_airdynamic::ports::store::{AirhouseStore, DecisionKey, Prior, ReadScope, RunKind, Window};
use oxy_airdynamic::ports::{PortError, Ports, RecordPorts, RecordTarget};
use oxy_airdynamic::prediction::{
    L2Out, PullCall, RecordCall, pull, record_decisions, record_predictions,
};
use oxy_airdynamic::rows::{DecisionRows, ProducerRows, summarize};
use oxy_airdynamic::run_error::RunError;
use oxy_airdynamic_wire::codes::{CheckCode, PredictionSource, WorldKind};
use oxy_airdynamic_wire::world::parse_world;
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

mod ingest;

const WS: Uuid = Uuid::from_u128(0xB7);

fn build() -> ModuleBuild {
    ModuleBuild {
        store_key: None,
        id: Arc::from("build-1"),
        schema_hash: [0; 16],
    }
}

/// One fake stack, shared by the record ports and the run ports.
struct Stack {
    store: Arc<FakeStore>,
    ledger: Arc<FakeLedger>,
    registry: Arc<FakeRegistry>,
    clock: Arc<FakeClock>,
    semantic: Arc<FakeSemantic>,
}

fn stack(now_us: i64) -> Stack {
    let clock = Arc::new(FakeClock::at(now_us));
    Stack {
        store: Arc::new(FakeStore::new()),
        ledger: Arc::new(FakeLedger::new(clock.clone(), "rev-1", Some(build()))),
        registry: Arc::new(FakeRegistry::default()),
        clock,
        semantic: Arc::new(FakeSemantic::default()),
    }
}

impl Stack {
    fn record_ports(&self) -> RecordPorts {
        RecordPorts {
            store: self.store.clone(),
            ledger: self.ledger.clone(),
            registry: self.registry.clone(),
            clock: self.clock.clone(),
        }
    }

    fn ports(&self) -> Ports {
        Ports {
            store: self.store.clone(),
            semantic: self.semantic.clone(),
            module: Arc::new(FakeModule),
            definitions: Arc::new(FakeDefinitions::default()),
            ledger: self.ledger.clone(),
            effects: Arc::new(FakeEffects::default()),
            registry: self.registry.clone(),
            clock: self.clock.clone(),
        }
    }
}

fn target() -> RecordTarget {
    RecordTarget {
        workspace_id: WS,
        world: "shop".into(),
        app_id: Uuid::from_u128(9),
        environment: "production".into(),
    }
}

fn call<'a>(
    at: &'a RecordTarget,
    w: &'a CompiledWorld,
    source: PredictionSource,
) -> RecordCall<'a> {
    RecordCall {
        at,
        world: w,
        world_kind: WorldKind::Real,
        source,
    }
}

fn scope(from: i64, to: i64) -> ReadScope {
    ReadScope {
        workspace_id: WS,
        world: Arc::from("shop"),
        world_kind: WorldKind::Real,
        window: Window {
            from,
            to,
            settled_through: to,
        },
        obs_from: from,
        warehouse_issued_from_us: 0,
        warehouse_issued_to_us: 0,
        first_seen: vec![],
    }
}

/// Two pusher rows; row 1's own stock landed after its issue: a leak.
fn leaky_rows() -> ProducerRows {
    let a = super::with(next_day("A"), &[(STOCK, 20.0)]);
    let b = super::with(next_day("B"), &[(STOCK, 20.0)]);
    let issued = a.issued_at;
    stamped(
        rows("pusher", &[a, b]),
        STOCK,
        vec![None, Some(issued + HOUR_US)],
    )
}

#[tokio::test]
async fn record_writes_then_commits() {
    let s = stack(LIVE_NOW);
    s.store.put_support(WS, "shop", bins_for("pusher", false));
    let (at, w) = (target(), world());
    let out = record_predictions(
        &s.record_ports(),
        &call(&at, &w, PredictionSource::HostOp),
        leaky_rows(),
    )
    .await
    .unwrap();
    assert_eq!(out.accepted, 1);
    assert_eq!(
        out.rejected,
        vec![RowIssue {
            row: 1,
            code: IssueCode::Leak
        }]
    );
    assert_eq!(
        s.store.ops(),
        [
            "support",
            "state_at",
            "predictions_by_id",
            "append",
            "commit"
        ]
    );
    let runs = s.store.committed_runs();
    assert_eq!(runs.len(), 1);
    let run = &runs[0];
    assert_eq!(run.kind, RunKind::Ingest);
    assert_eq!(run.source, PredictionSource::HostOp);
    assert_eq!(run.written_at_us, LIVE_NOW);
    assert_eq!(run.stamp.revision, "rev-1");
    assert_eq!(run.stamp.module_build, "");
    assert_eq!(&*run.stamp.kernel, oxy_airdynamic::KERNEL_VERSION);

    let summary = s.ledger.check_rows(run);
    assert_eq!(summary, summarize(&s.store.checks(&run.run_id)));
    let leak = summary.check.iter().position(|&c| c == CheckCode::Leak);
    assert_eq!(leak.map(|i| summary.count[i]), Some(1));

    let prior = s.store.committed(&scope(D + 1, D + 1)).await.unwrap();
    let ids: Vec<_> = prior
        .predictions
        .iter()
        .flat_map(|b| b.id.clone())
        .collect();
    assert_eq!(ids.len(), 1);
    assert_eq!(
        prior.predictions[0].series,
        vec![SeriesKey::new("shop", "units", "A")]
    );
    assert_eq!(prior.predictions[0].recorded_at, vec![LIVE_NOW]);
}

#[tokio::test]
async fn record_over_cap_is_refused() {
    let s = stack(LIVE_NOW);
    let (at, w) = (target(), world());
    let many: Vec<_> = (0..10_001).map(|i| next_day(&format!("e{i}"))).collect();
    let r = rows("pusher", &many);
    let got = record_predictions(
        &s.record_ports(),
        &call(&at, &w, PredictionSource::HostOp),
        r.clone(),
    )
    .await;
    assert!(matches!(
        got,
        Err(RunError::Port(PortError::TooMany {
            got: 10_001,
            max: 10_000
        }))
    ));
    assert!(s.store.ops().is_empty(), "refused before any read");
    assert_eq!(s.registry.len(), 0);
    let mut r = r;
    r.producer = Arc::from("vendor");
    let warehouse = record_predictions(
        &s.record_ports(),
        &call(&at, &w, PredictionSource::Warehouse),
        r,
    )
    .await
    .unwrap();
    assert_eq!(warehouse.accepted, 10_001, "the warehouse pull is uncapped");
}

#[tokio::test]
async fn refused_call_writes_nothing() {
    let s = stack(LIVE_NOW);
    let (at, w) = (target(), world());
    let got = record_predictions(
        &s.record_ports(),
        &call(&at, &w, PredictionSource::HostOp),
        rows("ghost", &[next_day("A")]),
    )
    .await;
    assert!(matches!(got, Err(RunError::Port(PortError::Refused(_)))));
    assert!(s.store.ops().is_empty());
    assert!(s.store.committed_runs().is_empty());
    assert_eq!(s.registry.len(), 0);
}

#[tokio::test]
async fn resend_is_counted_as_accepted_and_not_reappended() {
    let s = stack(LIVE_NOW);
    let (at, w) = (target(), world());
    let c = call(&at, &w, PredictionSource::Http);
    let r = rows("pusher", &[next_day("A")]);
    record_predictions(&s.record_ports(), &c, r.clone())
        .await
        .unwrap();
    s.clock.advance(60_000_000);
    let again = record_predictions(&s.record_ports(), &c, r).await.unwrap();
    assert_eq!(again.accepted, 1, "accepted = accepted rows + unchanged");
    let prior = s.store.committed(&scope(D + 1, D + 1)).await.unwrap();
    assert_eq!(
        prior.predictions[0].recorded_at,
        vec![LIVE_NOW],
        "first-seen kept"
    );
}

// ---- The warehouse pull --------------------------------------------------------------------

/// The measures the pull asks for: the vendor's declared columns only.
const VENDOR_MEASURES: [&str; 3] = ["vf.p50", "vf.issued_at", "vf.model_version"];

/// Vendor rows for day `D + 1`, per entity: (entity, issued_at, p50).
fn vendor_rows(rs: &[(&str, i64, f64)]) -> StageRows {
    let n = rs.len();
    StageRows {
        entity: rs.iter().map(|r| Arc::from(r.0)).collect(),
        t: vec![D + 1; n],
        columns: BTreeMap::from([
            (
                "vf.p50".into(),
                Column::F64(rs.iter().map(|r| Some(r.2)).collect()),
            ),
            (
                "vf.issued_at".into(),
                Column::I64(rs.iter().map(|r| Some(r.1)).collect()),
            ),
            (
                "vf.model_version".into(),
                Column::Str(vec![Some(Arc::from("v1")); n]),
            ),
        ]),
    }
}

const ISSUED: i64 = D * DAY_US + 10 * HOUR_US;

struct Pulled {
    out: L2Out,
}

async fn pull_once(s: &Stack, prior: &Prior, l1_state: &StateBatch) -> Pulled {
    pull_with(s, Arc::new(FakeModule), prior, l1_state).await
}

async fn pull_with(
    s: &Stack,
    module: Arc<dyn WorldModuleRunner>,
    prior: &Prior,
    l1_state: &StateBatch,
) -> Pulled {
    let (w, b) = (world(), build());
    let window = Window {
        from: D + 1,
        to: D + 1,
        settled_through: D,
    };
    let c = PullCall {
        params: &Default::default(),
        workspace_id: WS,
        world: &w,
        world_kind: WorldKind::Real,
        build: &b,
        window: &window,
        l1_state,
        now_us: LIVE_NOW,
    };
    Pulled {
        out: pull(
            &Ports {
                module,
                ..s.ports()
            },
            &c,
            prior,
        )
        .await
        .unwrap(),
    }
}

fn pulled_ids(o: &L2Out) -> Vec<SeriesKey> {
    o.predictions
        .iter()
        .flat_map(|b| b.series.clone())
        .collect()
}

#[tokio::test]
async fn warehouse_pull_records_vendor_rows() {
    let s = stack(LIVE_NOW);
    s.semantic
        .set(&VENDOR_MEASURES, vendor_rows(&[("A", ISSUED, 12.0)]));
    let p = pull_once(&s, &Prior::default(), &StateBatch::default()).await;
    assert_eq!(
        pulled_ids(&p.out),
        vec![SeriesKey::new("shop", "units", "A")]
    );
    let b = &p.out.predictions[0];
    assert_eq!((b.levels.clone(), b.q.clone()), (vec![0.5], vec![12.0]));
    assert_eq!(b.recorded_at, vec![LIVE_NOW]);
    assert_eq!(s.registry.len(), 1, "the vendor model was upserted");
}

#[tokio::test]
async fn warehouse_repull_unchanged_writes_nothing() {
    let s = stack(LIVE_NOW);
    s.semantic
        .set(&VENDOR_MEASURES, vendor_rows(&[("A", ISSUED, 12.0)]));
    let first = pull_once(&s, &Prior::default(), &StateBatch::default()).await;
    assert_eq!(pulled_ids(&first.out).len(), 1);
    let prior = Prior {
        predictions: first.out.predictions.clone(),
        ..Prior::default()
    };
    let again = pull_once(&s, &prior, &StateBatch::default()).await;
    assert!(again.out.predictions.is_empty(), "nothing re-appended");
    assert!(again.out.state.is_empty());
    let unchanged = (0..again.out.findings.len())
        .find(|&i| again.out.findings.check[i] == CheckCode::Unchanged)
        .map(|i| again.out.findings.count[i]);
    assert_eq!(unchanged, Some(1));
}

#[tokio::test]
async fn pull_reads_no_airhouse() {
    let s = stack(LIVE_NOW);
    s.semantic
        .set(&VENDOR_MEASURES, vendor_rows(&[("A", ISSUED, 12.0)]));
    s.store.put_support(WS, "shop", bins_for("vendor", false));
    let p = pull_once(&s, &Prior::default(), &StateBatch::default()).await;
    assert_eq!(pulled_ids(&p.out).len(), 1);
    assert_eq!(s.store.committed_reads(), 0);
    assert!(
        s.store.ops().is_empty(),
        "no state_at, no support, no read at all"
    );
    assert_eq!(s.semantic.queries(), 1, "one query per warehouse producer");
}

/// L1's state for `entity`'s stock at `D + 1`, available at `at`.
fn stock_state(entity: &str, value: f64, at: i64) -> StateBatch {
    StateBatch {
        series: vec![SeriesKey::new("shop", "units", entity)],
        t: vec![D + 1],
        feature: vec![FeatureId::from(STOCK)],
        value: vec![value],
        available_at: vec![at],
    }
}

/// [`FakeModule`] whose ingest adds the stock feature at 20 to every row, available at
/// `at(issued_at)` (`None`: unstamped, seen at issue).
struct WithStock(fn(i64) -> Option<i64>);

#[async_trait::async_trait]
impl WorldModuleRunner for WithStock {
    async fn derive(&self, c: &ModuleCall<'_>, rows: StageRows) -> Result<StageRows, PortError> {
        FakeModule.derive(c, rows).await
    }
    async fn observe(
        &self,
        c: &ModuleCall<'_>,
        rows: &StageRows,
        aux: Option<&StageRows>,
    ) -> Result<ObservedRows, PortError> {
        FakeModule.observe(c, rows, aux).await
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
        let mut out = FakeModule.ingest(c, producer, rows).await?;
        let stamps = out.issued_at.iter().map(|&i| (self.0)(i)).collect();
        out.features
            .insert(FeatureId::from(STOCK), vec![20.0; out.len()]);
        out.feature_available_at
            .insert(FeatureId::from(STOCK), stamps);
        out.check_shape()
            .map_err(|e| PortError::Refused(e.to_string()))?;
        Ok(out)
    }
}

fn found(o: &L2Out, code: CheckCode) -> Vec<Option<SeriesKey>> {
    (0..o.findings.len())
        .filter(|&i| o.findings.check[i] == code)
        .map(|i| o.findings.series[i].clone())
        .collect()
}

#[tokio::test]
async fn state_at_the_target_step_is_never_a_leak() {
    let s = stack(LIVE_NOW);
    s.semantic
        .set(&VENDOR_MEASURES, vendor_rows(&[("A", ISSUED, 12.0)]));
    // L1 observed the target day's stock after the vendor issued; the module's own stock
    // feature is unstamped. The pull draws nothing from state for the leak check.
    let l1 = stock_state("A", 20.0, LIVE_NOW);
    let p = pull_with(&s, Arc::new(WithStock(|_| None)), &Prior::default(), &l1).await;
    assert_eq!(
        pulled_ids(&p.out),
        vec![SeriesKey::new("shop", "units", "A")]
    );
    assert!(found(&p.out, CheckCode::Leak).is_empty());
}

#[tokio::test]
async fn pulled_row_with_a_late_own_feature_is_a_leak() {
    let s = stack(LIVE_NOW);
    s.semantic
        .set(&VENDOR_MEASURES, vendor_rows(&[("A", ISSUED, 12.0)]));
    let late = WithStock(|issued| Some(issued + HOUR_US));
    let p = pull_with(
        &s,
        Arc::new(late),
        &Prior::default(),
        &StateBatch::default(),
    )
    .await;
    assert!(p.out.predictions.is_empty());
    assert_eq!(
        found(&p.out, CheckCode::Leak),
        vec![Some(SeriesKey::new("shop", "units", "A"))]
    );
}

/// Horizons are [1], so the run reads state from day D; this row was issued on D − 5.
const EARLY: i64 = D * DAY_US - 5 * DAY_US;

#[tokio::test]
async fn new_row_issued_before_the_state_range_is_recorded_out_of_support() {
    let s = stack(LIVE_NOW);
    s.semantic
        .set(&VENDOR_MEASURES, vendor_rows(&[("A", EARLY, 12.0)]));
    let prior = Prior {
        support: vec![bins_for("vendor", false)],
        ..Prior::default()
    };
    let p = pull_once(&s, &prior, &StateBatch::default()).await;
    assert_eq!(
        pulled_ids(&p.out),
        vec![SeriesKey::new("shop", "units", "A")],
        "never dropped"
    );
    assert!(
        p.out.predictions[0].support_violation[0] > 0,
        "out of support"
    );
    assert_eq!(
        found(&p.out, CheckCode::StateMissing),
        vec![Some(SeriesKey::new("shop", "units", "A"))]
    );
}

#[tokio::test]
async fn recorded_row_issued_before_the_state_range_is_unchanged() {
    let s = stack(LIVE_NOW);
    s.semantic
        .set(&VENDOR_MEASURES, vendor_rows(&[("A", EARLY, 12.0)]));
    let first = pull_once(&s, &Prior::default(), &StateBatch::default()).await;
    assert_eq!(pulled_ids(&first.out).len(), 1);
    let prior = Prior {
        predictions: first.out.predictions.clone(),
        support: vec![bins_for("vendor", false)],
        ..Prior::default()
    };
    let again = pull_once(&s, &prior, &StateBatch::default()).await;
    assert!(again.out.predictions.is_empty());
    assert!(found(&again.out, CheckCode::StateMissing).is_empty());
    assert_eq!(found(&again.out, CheckCode::Unchanged), vec![None]);
}

/// Stock and price for `A` at day `D − 1`, in support, available an hour before [`ISSUED`].
fn in_support_state() -> StateBatch {
    let at = ISSUED - HOUR_US;
    StateBatch {
        series: vec![SeriesKey::new("shop", "units", "A"); 2],
        t: vec![D - 1; 2],
        feature: vec![FeatureId::from(STOCK), FeatureId::from(PRICE)],
        value: vec![10.0, 3.0],
        available_at: vec![at, at],
    }
}

fn assert_in_support(o: &L2Out) {
    assert_eq!(pulled_ids(o), vec![SeriesKey::new("shop", "units", "A")]);
    assert_eq!(o.predictions[0].support_violation, vec![0]);
    assert!(found(o, CheckCode::StateMissing).is_empty());
    assert!(found(o, CheckCode::SupportViolation).is_empty());
}

#[tokio::test]
async fn pull_support_reads_l1_state() {
    let s = stack(LIVE_NOW);
    s.semantic
        .set(&VENDOR_MEASURES, vendor_rows(&[("A", ISSUED, 12.0)]));
    let prior = Prior {
        support: vec![bins_for("vendor", true)],
        ..Prior::default()
    };
    let p = pull_once(&s, &prior, &in_support_state()).await;
    assert_in_support(&p.out);
}

#[tokio::test]
async fn pull_support_reads_prior_state() {
    let s = stack(LIVE_NOW);
    s.semantic
        .set(&VENDOR_MEASURES, vendor_rows(&[("A", ISSUED, 12.0)]));
    let prior = Prior {
        support: vec![bins_for("vendor", true)],
        state: in_support_state(),
        ..Prior::default()
    };
    let p = pull_once(&s, &prior, &StateBatch::default()).await;
    assert_in_support(&p.out);
}

#[tokio::test]
async fn inverted_window_pulls_nothing() {
    let s = stack(LIVE_NOW);
    let (w, b) = (world(), build());
    let window = Window {
        from: D + 2,
        to: D + 1,
        settled_through: D,
    };
    let state = StateBatch::default();
    let c = PullCall {
        params: &Default::default(),
        workspace_id: WS,
        world: &w,
        world_kind: WorldKind::Real,
        build: &b,
        window: &window,
        l1_state: &state,
        now_us: LIVE_NOW,
    };
    let out = pull(&s.ports(), &c, &Prior::default()).await.unwrap();
    assert!(out.predictions.is_empty() && out.findings.is_empty());
    assert_eq!(s.semantic.queries(), 0);
}

// ---- Decisions -----------------------------------------------------------------------------

/// The shop world with a stage that declares the `order` action.
fn acting_world() -> CompiledWorld {
    let text = SHOP.replacen(
        "stages:\n",
        concat!(
            "stages:\n  - name: acts\n",
            "    grain: { entity: stores.store, time: sales.day, step: day }\n",
            "    action: [order]\n",
        ),
        1,
    );
    CompiledWorld {
        def: parse_world(&text).unwrap(),
        ..world()
    }
}

fn decision(taken: f64) -> DecisionRows {
    DecisionRows {
        series: vec![SeriesKey::new("shop", "units", "A")],
        t: vec![D + 1],
        action: vec![FeatureId::from("order")],
        recommended: vec![Some(10.0)],
        taken: vec![taken],
        propensity: vec![None],
        arm: vec![None],
        policy_version: vec![Arc::from("p1")],
    }
}

fn key() -> DecisionKey {
    DecisionKey {
        series: SeriesKey::new("shop", "units", "A"),
        t: D + 1,
        action: FeatureId::from("order"),
    }
}

#[tokio::test]
async fn decision_overwrite_is_flagged() {
    let s = stack(LIVE_NOW);
    let (at, w) = (target(), acting_world());
    let c = call(&at, &w, PredictionSource::HostOp);
    let first = record_decisions(&s.record_ports(), &c, decision(10.0))
        .await
        .unwrap();
    assert_eq!(first.accepted, 1);
    s.clock.advance(HOUR_US);
    let second = record_decisions(&s.record_ports(), &c, decision(12.0))
        .await
        .unwrap();
    assert_eq!(second.accepted, 1);

    let read = s
        .store
        .decisions_by_key(WS, "shop", WorldKind::Real, &[key()])
        .await
        .unwrap();
    assert_eq!(read.taken, vec![10.0, 12.0], "both versions are kept");
    assert_eq!(read.recorded_at, vec![LIVE_NOW, LIVE_NOW + HOUR_US]);
    assert_eq!(
        read.first_seen,
        vec![true, false],
        "the first-seen version is unchanged"
    );
    assert_eq!(read.mutated, vec![false, true], "storage is append-only");
    let m = decision_mutations(&[0, 0], &read.recorded_at, &read.taken).unwrap();
    assert_eq!(m.mutated, vec![true, true], "both versions read as mutated");

    let runs = s.store.committed_runs();
    assert_eq!(runs.len(), 2);
    assert_ne!(runs[0].run_id, runs[1].run_id);
    let detail = s.store.checks(&runs[1].run_id);
    assert_eq!(detail.check, vec![CheckCode::MutatedDecision]);
    assert_eq!(
        detail.series,
        vec![Some(SeriesKey::new("shop", "units", "A"))]
    );
    let summary = s.ledger.check_rows(&runs[1]);
    assert_eq!(
        (summary.check.clone(), summary.count.clone()),
        (vec![CheckCode::MutatedDecision], vec![1])
    );
    assert!(s.store.checks(&runs[0].run_id).is_empty());

    // Re-sending the latest value appends nothing.
    s.clock.advance(HOUR_US);
    let again = record_decisions(&s.record_ports(), &c, decision(12.0))
        .await
        .unwrap();
    assert_eq!(again.accepted, 1);
    let read = s
        .store
        .decisions_by_key(WS, "shop", WorldKind::Real, &[key()])
        .await
        .unwrap();
    assert_eq!(read.len(), 2);
}

#[tokio::test]
async fn non_finite_decision_is_rejected() {
    let s = stack(LIVE_NOW);
    let (at, w) = (target(), acting_world());
    let out = record_decisions(
        &s.record_ports(),
        &call(&at, &w, PredictionSource::HostOp),
        decision(f64::NAN),
    )
    .await
    .unwrap();
    assert_eq!(out.accepted, 0);
    assert_eq!(
        out.rejected,
        vec![RowIssue {
            row: 0,
            code: IssueCode::NanValue
        }]
    );
}

#[tokio::test]
async fn record_for_another_world_is_refused() {
    let s = stack(LIVE_NOW);
    let w = world();
    let at = RecordTarget {
        world: "mall".into(),
        ..target()
    };
    let got = record_predictions(
        &s.record_ports(),
        &call(&at, &w, PredictionSource::HostOp),
        rows("pusher", &[row("A", D + 1, ISSUED)]),
    )
    .await;
    assert!(matches!(got, Err(RunError::Port(PortError::Refused(_)))));
    assert!(s.store.ops().is_empty());
}

async fn refused_decisions(rows: DecisionRows) {
    let s = stack(LIVE_NOW);
    let (at, w) = (target(), acting_world());
    let got = record_decisions(
        &s.record_ports(),
        &call(&at, &w, PredictionSource::HostOp),
        rows,
    )
    .await;
    assert!(matches!(got, Err(RunError::Port(PortError::Refused(_)))));
    assert!(s.store.ops().is_empty(), "refused before any read or write");
    assert!(s.store.committed_runs().is_empty());
}

#[tokio::test]
async fn decision_for_another_worlds_series_is_refused() {
    let mut rows = decision(10.0);
    rows.series[0] = SeriesKey::new("mall", "units", "A");
    refused_decisions(rows).await;
}

#[tokio::test]
async fn undeclared_decision_action_is_refused() {
    let mut rows = decision(10.0);
    rows.action[0] = FeatureId::from("discount");
    refused_decisions(rows).await;
}
