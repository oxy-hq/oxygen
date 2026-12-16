//! Re-runs of the toy world: bit-identical on a fresh stack, nothing new on the same store,
//! one restated observation rescoring exactly its own rows (ruling 3), and a world with nothing
//! in it.
//!
//! "Adds nothing" is scoped by ruling 3 to observations, state, predictions, scores and score
//! levels: a re-run still writes its commit marker and its `checks` (findings re-fire each
//! run).

use super::*;
use oxy_airdynamic::batch::{ObservationBatch, PredictionBatch, StateBatch};
use oxy_airdynamic::ports::store::{AirhouseStore, ReadScope, Window};
use oxy_airdynamic::rows::FindingBatch;
use proptest::prelude::*;

/// The rows ruling 3 scopes "adds nothing" to.
pub(super) fn new_rows(a: &Appended) -> usize {
    let predictions: usize = a.predictions.iter().map(PredictionBatch::len).sum();
    a.observations.len() + a.state.len() + predictions + a.scores.len() + a.levels.len()
}

fn bits(v: &[f64]) -> Vec<u64> {
    v.iter().map(|x| x.to_bits()).collect()
}

fn opt_bits(v: &[Option<f64>]) -> Vec<Option<u64>> {
    v.iter().map(|x| x.map(f64::to_bits)).collect()
}

fn observation_bits(o: &ObservationBatch) -> [Vec<u64>; 2] {
    [bits(&o.lo), bits(&o.hi)]
}

fn state_bits(s: &StateBatch) -> Vec<u64> {
    bits(&s.value)
}

fn prediction_bits(p: &PredictionBatch) -> (Vec<u64>, Vec<u64>, [Vec<Option<u64>>; 3]) {
    let opts = [
        opt_bits(&p.point),
        opt_bits(&p.epistemic_sd),
        opt_bits(&p.prob),
    ];
    (bits(&p.levels), bits(&p.q), opts)
}

fn score_bits(s: &ScoreBatch) -> (Vec<Vec<u64>>, Vec<Vec<Option<u64>>>) {
    let plain = [&s.residual, &s.point, &s.y_ref, &s.cover.credit];
    let opts = [&s.z, &s.log_score, &s.pit_u, &s.value_weight];
    (
        plain.iter().map(|v| bits(v)).collect(),
        opts.iter().map(|v| opt_bits(v)).collect(),
    )
}

fn finding_bits(f: &FindingBatch) -> Vec<Option<u64>> {
    opt_bits(&f.value)
}

/// Two appends equal field by field: every float column by `to_bits`, and the whole append
/// (run id, write time and stamp included) by its `Debug` form, which spells every field.
fn assert_bit_identical(a: &Appended, b: &Appended) {
    assert_eq!(format!("{a:?}"), format!("{b:?}"));
    assert_eq!(
        observation_bits(&a.observations),
        observation_bits(&b.observations)
    );
    assert_eq!(state_bits(&a.state), state_bits(&b.state));
    let pa: Vec<_> = a.predictions.iter().map(prediction_bits).collect();
    let pb: Vec<_> = b.predictions.iter().map(prediction_bits).collect();
    assert_eq!(pa, pb);
    assert_eq!(score_bits(&a.scores), score_bits(&b.scores));
    assert_eq!(bits(&a.levels.value), bits(&b.levels.value));
    assert_eq!(bits(&a.levels.level), bits(&b.levels.level));
    assert_eq!(finding_bits(&a.findings), finding_bits(&b.findings));
}

#[tokio::test]
async fn rerun_fresh_is_bit_identical() {
    let (one, two) = (toy().await, toy().await);
    one.run().await.unwrap();
    two.run().await.unwrap();
    let (a, b) = (one.store.appended(), two.store.appended());
    assert_eq!(a.len(), b.len());
    assert!(a.iter().any(|x| x.run.kind == RunKind::Score));
    for (x, y) in a.iter().zip(&b) {
        assert_bit_identical(x, y);
    }
    let run = &one.last_score_run().run;
    let summary = |w: &World| format!("{:?}", w.ledger.check_rows(run));
    assert_eq!(summary(&one), summary(&two), "the ledger's check summaries");
    assert!(!one.ledger.check_rows(run).check.is_empty());
}

/// Everything committed, deduped as a reader sees it.
async fn reader_view(w: &World) -> String {
    let scope = ReadScope {
        workspace_id: WS,
        world: Arc::from("toy"),
        world_kind: WorldKind::Real,
        window: Window {
            from: 0,
            to: 1_000,
            settled_through: 1_000,
        },
        obs_from: 0,
        warehouse_issued_from_us: 0,
        warehouse_issued_to_us: i64::MAX,
        first_seen: vec![],
    };
    let prior = w.store.committed(&scope).await.unwrap();
    format!("{prior:?} {:?}", w.store.scored(WS, "toy"))
}

#[tokio::test]
async fn rerun_same_store_adds_nothing() {
    let w = toy().await;
    w.run().await.unwrap();
    let before = reader_view(&w).await;
    assert!(new_rows(&w.last_score_run()) > 0, "the first run writes");
    w.run().await.unwrap();
    let runs = w.score_runs();
    assert_eq!(runs.len(), 2);
    assert_ne!(runs[0].run.run_id, runs[1].run.run_id);
    assert_eq!(new_rows(&runs[1]), 0, "{:?}", runs[1]);
    assert_eq!(reader_view(&w).await, before);
}

/// Ruling 3: at the same `now`, A102 restated from `right [30, ∞)` to exact 35 rescores
/// exactly the pusher's and `ref:zero`'s A102.
#[tokio::test]
async fn restatement_rescores() {
    restate_a102(false).await;
}

/// The restated and the original A102 observation share `observed_at` (both `now`): the
/// reader breaks that tie on the runs' stamped `written_at`, never on `run_id`, so the
/// restatement still wins when run ids sort the other way (F1 ruling).
#[tokio::test]
async fn restatement_rescores_with_descending_run_ids() {
    restate_a102(true).await;
}

/// The restatement, then a third run at the same `now` that adds nothing.
async fn restate_a102(descending: bool) {
    let w = toy_with(descending).await;
    w.run().await.unwrap();
    let mut cells = TOY_CELLS;
    cells[1] = Cell::exact("A", 102, 35.0);
    w.observe(&cells);
    w.run().await.unwrap();
    let second = w.last_score_run();
    assert_eq!(
        scored_keys(&second.scores),
        keys(&[("pusher", "A", 102), ("ref:zero", "A", 102)])
    );
    let o = &second.observations;
    assert_eq!(o.len(), 1, "{o:?}");
    let exact35 = obs_version(35.0, 35.0, CensorKind::Exact);
    assert_eq!(o.obs_version[0], exact35);
    let i = row(&second.scores, "pusher", "A", 102);
    assert_eq!(second.scores.obs_version[i], exact35);
    assert_eq!(
        second.scores.obs_observed_at[i], o.observed_at[0],
        "the new observation's"
    );
    let winner = w.store.scored(WS, "toy")[&pusher_id(102)];
    assert_eq!(
        winner,
        (CensorKind::Exact, exact35),
        "the reader's winning score"
    );
    w.run().await.unwrap();
    let third = w.last_score_run();
    assert_eq!(
        new_rows(&third),
        0,
        "settled after the restatement: {third:?}"
    );
}

#[tokio::test]
async fn empty_everything() {
    let mut def = toy_def();
    def.producers.clear();
    let w = World::new(def);
    w.run().await.unwrap();
    let runs = w.store.appended();
    assert_eq!(runs.len(), 1, "one score run");
    let a = &runs[0];
    assert_eq!(new_rows(a), 0, "{a:?}");
    assert!(a.decisions.is_empty() && a.findings.is_empty(), "{a:?}");
    assert!(w.ledger.check_rows(&a.run).check.is_empty());
}

const ENTITIES: [&str; 3] = ["A", "B", "C"];

/// One drawn cell: `None` is no row; else (units, on_hand = 0, open = 0, pushed, pulled).
type Drawn = Option<(Option<u8>, bool, bool, bool, bool)>;

fn drawn() -> impl Strategy<Value = Drawn> {
    let units = prop::option::weighted(0.85, 0u8..50);
    let flags = (any::<bool>(), any::<bool>(), any::<bool>(), any::<bool>());
    prop::option::weighted(
        0.8,
        (units, flags).prop_map(|(u, f)| (u, f.0, f.1, f.2, f.3)),
    )
}

/// Up to 3 entities × 8 days from t = 100, each cell drawn.
fn small_world() -> impl Strategy<Value = Vec<(&'static str, i64, Drawn)>> {
    (1usize..=3, 1i64..=8).prop_flat_map(|(e, d)| {
        let cells: Vec<(&'static str, i64)> = (0..e)
            .flat_map(|i| (100..100 + d).map(move |t| (ENTITIES[i], t)))
            .collect();
        prop::collection::vec(drawn(), cells.len())
            .prop_map(move |v| cells.iter().zip(v).map(|(c, x)| (c.0, c.1, x)).collect())
    })
}

/// The drawn world, seeded: rows into the semantic model, pushed rows recorded, pulled rows
/// into the warehouse.
async fn seeded(drawn: &[(&'static str, i64, Drawn)]) -> World {
    let w = World::new(toy_def());
    let present = drawn.iter().filter_map(|(e, t, x)| x.map(|x| (*e, *t, x)));
    let mut cells = vec![];
    let (mut pushed, mut pulled) = (vec![], vec![]);
    for (entity, t, (units, stockout, closed, push, pull)) in present {
        cells.push(Cell {
            entity,
            t,
            units: units.map(f64::from),
            on_hand: if stockout { 0.0 } else { 1.0 },
            open: if closed { 0.0 } else { 1.0 },
        });
        if push {
            pushed.push((entity, t));
        }
        if pull {
            pulled.push((entity, t, 20.0));
        }
    }
    w.observe(&cells);
    w.vendor(&pulled);
    w.push(&pushed).await;
    w
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    #[test]
    fn rerun_idempotent(drawn in small_world()) {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let second = rt.block_on(async {
            let w = seeded(&drawn).await;
            w.run().await.unwrap();
            w.run().await.unwrap();
            w.last_score_run()
        });
        prop_assert_eq!(new_rows(&second), 0, "{:?}", second);
    }
}
