//! `run_world` with a warehouse producer: the pull runs inside a full run, and a state key both
//! L1 and the pull produce is written once, with L1's value.

use super::*;
use oxy_airdynamic::batch::{EventBatch, FeatureId, StateBatch};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::module::{ModuleCall, ObservedRows};
use oxy_airdynamic::ports::store::AirhouseStore;
use std::collections::BTreeSet;

const SHOP: &str = r#"
name: toy
module: ./toy.world.ts
stages:
  - name: daily
    grain: { entity: stores.store, time: sales.day, step: day }
    state: [inv.on_hand]
targets:
  - { name: units, stage: daily, actual: sales.units, support: [0, .inf] }
producers:
  - name: vendor
    source: warehouse
    target: units
    rows: [vf.p50]
    issued_at: vf.issued_at
    model_version: vf.model_version
scoring:
  schedule: "0 5 * * *"
  observation_lag: 1d
  settle_after: 2d
  restatement_lookback: 5d
  horizons: [1]
  coverage: [0.8]
"#;

const ON_HAND: &str = "inv.on_hand";
/// L1 reads `on_hand` 5 everywhere; a vendor row for step `t` carries `100 + t` as its own
/// feature, so every pulled value differs from L1's and from each other.
const L1_ON_HAND: f64 = 5.0;

fn vendor_on_hand(t: i64) -> f64 {
    100.0 + t as f64
}

/// [`FakeModule`], except that `ingest` gives every row an `inv.on_hand` feature of
/// [`vendor_on_hand`] at its target step.
struct FeatureModule;

#[async_trait::async_trait]
impl WorldModuleRunner for FeatureModule {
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
        let values = out.t.iter().map(|&t| vendor_on_hand(t)).collect();
        out.features.insert(FeatureId::from(ON_HAND), values);
        Ok(out)
    }
}

/// The shop stack: A has units 30, 15 and null at t = 101..103 (on hand 5), and the vendor
/// forecasts A at t = 102 (median 20), issued at noon on day 101.
fn shop() -> Stack {
    let mut s = Stack::new(None);
    s.definitions.insert(
        WS,
        CompiledWorld {
            def: parse_world(SHOP).unwrap(),
            revision: Arc::from("rev-1"),
            schema_hash: [0; 16],
        },
    );
    s.module = Arc::new(FeatureModule);
    let days = [(101, Some(30.0)), (102, Some(15.0)), (103, None)];
    let f = Column::F64;
    s.semantic.set(
        &[ON_HAND, "sales.units"],
        StageRows {
            entity: vec![Arc::from("A"); 3],
            t: days.iter().map(|d| d.0).collect(),
            columns: [
                (ON_HAND.to_string(), f(vec![Some(L1_ON_HAND); 3])),
                (
                    "sales.units".to_string(),
                    f(days.iter().map(|d| d.1).collect()),
                ),
            ]
            .into(),
        },
    );
    s.semantic.set(
        &["vf.issued_at", "vf.model_version", "vf.p50"],
        StageRows {
            entity: vec![Arc::from("A")],
            t: vec![102],
            columns: [
                (
                    "vf.issued_at".to_string(),
                    Column::I64(vec![Some(issued(102))]),
                ),
                (
                    "vf.model_version".to_string(),
                    Column::Str(vec![Some(Arc::from("v1"))]),
                ),
                ("vf.p50".to_string(), f(vec![Some(20.0)])),
            ]
            .into(),
        },
    );
    s
}

fn vendor_id() -> [u8; 16] {
    prediction_id(&PredictionKey {
        world: "toy",
        world_kind: WorldKind::Real,
        target: "units",
        series_key: "toy|units|A",
        producer: "vendor",
        model_version: "v1",
        config_hash: "",
        issued_at_us: issued(102),
        target_step: 102,
    })
}

#[tokio::test]
async fn warehouse_rows_are_recorded_and_scored_in_one_run() {
    let s = shop();
    s.run().await.unwrap();
    let rows = s.trace.ops().iter().filter(|o| **o == "rows").count();
    assert_eq!(rows, 2, "L1's read and the pull's");
    assert_eq!(s.registry.len(), 1, "the vendor's identity registered");
    let recorded = s
        .fake_store()
        .predictions_by_id(WS, "toy", &[vendor_id()])
        .await
        .unwrap();
    let n: usize = recorded.iter().map(|b| b.len()).sum();
    assert_eq!(n, 1, "the pulled row is committed");
    let scored = s.fake_store().scored(WS, "toy");
    assert_eq!(scored[&vendor_id()], (CensorKind::Exact, exact(15.0)));
    let summary = s.ledger.inner.check_rows(&s.run_ref("run-0001"));
    assert!(summary.check.contains(&CheckCode::Missing), "{summary:?}");
}

/// Ruling (Task 10 concern 1): L1's observed value wins a state key the pull also produces.
#[tokio::test]
async fn shared_state_key_keeps_l1_value() {
    let s = shop();
    s.run().await.unwrap();
    let state = s.store.states().pop().unwrap();
    let key = |i: usize| {
        (
            state.series[i].0.to_string(),
            state.t[i],
            state.feature[i].0.to_string(),
        )
    };
    let keys: Vec<_> = (0..state.len()).map(key).collect();
    let unique: BTreeSet<_> = keys.iter().cloned().collect();
    assert_eq!(unique.len(), keys.len(), "one row per (series, t, feature)");
    let shared: Vec<usize> = (0..state.len())
        .filter(|&i| key(i) == ("toy|units|A".to_string(), 101, ON_HAND.to_string()))
        .collect();
    assert_eq!(shared.len(), 1, "{keys:?}");
    assert_eq!(
        state.value[shared[0]], L1_ON_HAND,
        "the world's record wins"
    );
    assert!(
        !state.value.contains(&vendor_on_hand(102)),
        "the producer's value is dropped"
    );
}

const VENDOR: [&str; 3] = ["vf.issued_at", "vf.model_version", "vf.p50"];

/// The vendor's rows: (t, issued_at), median 20, model `v1`.
fn vendor_rows(rows: &[(i64, i64)]) -> StageRows {
    let n = rows.len();
    StageRows {
        entity: vec![Arc::from("A"); n],
        t: rows.iter().map(|r| r.0).collect(),
        columns: [
            (
                "vf.issued_at".to_string(),
                Column::I64(rows.iter().map(|r| Some(r.1)).collect()),
            ),
            (
                "vf.model_version".to_string(),
                Column::Str(vec![Some(Arc::from("v1")); n]),
            ),
            ("vf.p50".to_string(), Column::F64(vec![Some(20.0); n])),
        ]
        .into(),
    }
}

/// The appended values of `state` under (toy|units|A, `t`, inv.on_hand).
fn on_hand_at(state: &StateBatch, t: i64) -> Vec<f64> {
    (0..state.len())
        .filter(|&i| &*state.series[i].0 == "toy|units|A" && state.t[i] == t)
        .filter(|&i| &*state.feature[i].0 == ON_HAND)
        .map(|i| state.value[i])
        .collect()
}

/// Ruling (review Important 1): two pulled rows issued in one step (horizons 1 and 2) give one
/// new state key; the first in L2's order (target step 100) is kept.
#[tokio::test]
async fn pulled_rows_sharing_a_new_key_keep_the_first() {
    let s = shop();
    // Both issued at noon on day 99, a step L1 does not read and nothing committed.
    s.semantic.set(
        &VENDOR,
        vendor_rows(&[(100, issued(100)), (101, issued(100))]),
    );
    s.run().await.unwrap();
    let state = s.store.states().pop().unwrap();
    assert_eq!(on_hand_at(&state, 99), vec![vendor_on_hand(100)]);
}

/// Ruling (review Important 1): a key an earlier run committed is never overwritten by L2,
/// even when this run's L1 does not re-emit it (its value is unchanged).
#[tokio::test]
async fn pull_never_overwrites_a_committed_key() {
    let s = shop();
    s.run().await.unwrap();
    let first = s.store.states().pop().unwrap();
    assert_eq!(on_hand_at(&first, 101), vec![L1_ON_HAND]);

    // A new vendor row issued in step 101 again; L1 reads on hand 5, unchanged.
    s.clock.advance(HOUR_US);
    s.semantic.set(
        &VENDOR,
        vendor_rows(&[(102, issued(102)), (103, issued(102))]),
    );
    s.run().await.unwrap();
    let second = s.store.states().pop().unwrap();
    assert_eq!(on_hand_at(&second, 101), Vec::<f64>::new(), "{second:?}");
}
