//! `LiveAirhouseStore`'s DDL and write path over an in-process DuckDB ([`DuckDbAirhouse`]):
//! the DDL applies, each literal round-trips exactly, and the encodings design §10.2 fixes
//! (an infinite bound, a zero-mass score, a retraction) land as stated. The engine's store
//! contract over the reads is in [`contract`], what it leaves open in [`reads`], and every
//! stored column, read back by hand, in [`columns`].

mod columns;
mod contract;
mod reads;

use crate::duckdb_airhouse::DuckDbAirhouse;
use oxy_airdynamic::batch::{
    ActionBatch, DecisionBatch, DetectionBatch, FeatureId, ModelRef, ObservationBatch,
    PredictionBatch, ScoreBatch, SeriesKey, StateBatch, TargetId, TrustFlag,
};
use oxy_airdynamic::ports::store::{AirhouseStore, CommitInfo, RunKind, RunRef};
use oxy_airdynamic::ports::{PortError, TrustLevel};
use oxy_airdynamic::rows::{Finding, FindingBatch, RunRows, ScoreLevels};
use oxy_airdynamic::testkit::{self, run_ref, stamp};
use oxy_airdynamic_wire::codes::{CensorKind, CheckCode};
use oxy_api_airdynamic::store::sql::{f64_lit, ts_lit};
use oxy_api_airdynamic::{AirhouseSql, LiveAirhouseStore};
use proptest::prelude::*;
use std::sync::Arc;
use uuid::Uuid;

/// Owned batches lent to [`RunRows`], each empty unless a test fills it.
struct Batches {
    obs: ObservationBatch,
    state: StateBatch,
    decisions: DecisionBatch,
    predictions: Vec<PredictionBatch>,
    scores: ScoreBatch,
    levels: ScoreLevels,
    findings: FindingBatch,
    detection: DetectionBatch,
    actions: ActionBatch,
}

impl Batches {
    fn new() -> Self {
        Self {
            obs: Default::default(),
            state: Default::default(),
            decisions: Default::default(),
            predictions: vec![],
            scores: ScoreBatch::empty(stamp()),
            levels: Default::default(),
            findings: Default::default(),
            detection: Default::default(),
            actions: Default::default(),
        }
    }

    fn rows(&self) -> RunRows<'_> {
        RunRows {
            observations: &self.obs,
            state: &self.state,
            decisions: &self.decisions,
            predictions: &self.predictions,
            scores: &self.scores,
            levels: &self.levels,
            findings: &self.findings,
            detection: &self.detection,
            actions: &self.actions,
        }
    }
}

fn duck() -> (Arc<DuckDbAirhouse>, LiveAirhouseStore, RunRef) {
    let db = Arc::new(DuckDbAirhouse::new());
    let store = LiveAirhouseStore::new(db.clone());
    (db, store, run_ref(testkit::WS, "run-1", RunKind::Score))
}

fn one(db: &DuckDbAirhouse, sql: &str) -> Vec<Option<String>> {
    let mut rows = db.query_now(sql).expect("query");
    assert_eq!(rows.len(), 1, "{sql}");
    rows.remove(0)
}

fn s(v: &str) -> Option<String> {
    Some(v.to_string())
}

fn series() -> SeriesKey {
    SeriesKey::new(testkit::WORLD, "units", "A")
}

/// One score row for `id`, point-only unless `log_score` is set.
fn push_score(sc: &mut ScoreBatch, kind: CensorKind, log_score: Option<f64>) {
    let i = sc.len();
    sc.prediction.push([i as u8 + 1; 16]);
    sc.obs_version.push([9; 16]);
    sc.obs_observed_at.push(1_734_480_000_123_456);
    sc.pred_recorded_at.push(-1_000_000_000_001);
    sc.series.push(series());
    sc.group.push(None);
    sc.target.push(TargetId::from("units"));
    sc.producer.push(ModelRef {
        model_id: Uuid::from_u128(0xBEEF),
        family: Arc::from("pusher"),
        version: Arc::from("v7"),
        config_hash: Arc::from("cfg-1"),
    });
    sc.horizon.push(1);
    sc.issued_at.push(5);
    sc.backfill.push(false);
    sc.settled.push(true);
    sc.t.push(10);
    sc.residual.push(1.5);
    sc.has_dist.push(log_score.is_some());
    sc.z.push(log_score.map(|_| 0.25));
    sc.informative.push(kind != CensorKind::Closed);
    sc.log_score.push(log_score);
    sc.zero_mass.push(log_score == Some(f64::NEG_INFINITY));
    sc.pit_u.push(log_score.map(|_| 0.5));
    sc.point.push(20.0);
    sc.value_weight.push(Some(2.0));
    sc.y_ref.push(20.0);
    sc.kind.push(kind);
    sc.support_violation.push(0);
}

async fn append(store: &LiveAirhouseStore, run: &RunRef, b: &Batches) {
    store.append(run, &b.rows()).await.expect("append");
}

#[tokio::test]
async fn ddl_applies_twice_on_duckdb() {
    let (db, _, _) = duck();
    db.ensure(testkit::WS).await.expect("first DDL");
    db.ensure(testkit::WS).await.expect("second DDL");
    let tables = one(
        &db,
        "SELECT CAST(count(*) AS VARCHAR) FROM information_schema.tables \
         WHERE table_schema = 'oxy_airdynamic'",
    );
    assert_eq!(tables, vec![s("14")]);
}

/// `v` written with [`f64_lit`] into a `DOUBLE` column and read back as text.
fn through_duckdb(db: &DuckDbAirhouse, v: f64) -> f64 {
    db.exec_now(&format!(
        "DELETE FROM lit_probe; INSERT INTO lit_probe VALUES ({})",
        f64_lit(v)
    ))
    .expect("insert");
    let cell = one(db, "SELECT CAST(v AS VARCHAR) FROM lit_probe");
    cell[0]
        .as_deref()
        .expect("a value")
        .parse()
        .expect("a float")
}

fn probe_db() -> DuckDbAirhouse {
    let db = DuckDbAirhouse::new();
    db.exec_now("CREATE TABLE lit_probe (v DOUBLE)")
        .expect("probe table");
    db
}

fn finite_f64() -> impl Strategy<Value = f64> {
    use proptest::num::f64 as f;
    prop_oneof![
        any::<u64>()
            .prop_map(f64::from_bits)
            .prop_filter("finite", |v| v.is_finite()),
        f::SUBNORMAL | f::ZERO | f::POSITIVE | f::NEGATIVE,
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]
    #[test]
    fn f64_lit_round_trips(v in finite_f64()) {
        thread_local!(static DB: DuckDbAirhouse = probe_db());
        let got = DB.with(|db| through_duckdb(db, v));
        prop_assert_eq!(got.to_bits(), v.to_bits(), "{:e} came back {:e}", v, got);
    }

    #[test]
    fn ts_lit_round_trips(us in -100_000_000_000_000_000i64..100_000_000_000_000_000i64) {
        thread_local!(static DB: DuckDbAirhouse = DuckDbAirhouse::new());
        let sql = format!("SELECT CAST(epoch_us({}) AS VARCHAR)", ts_lit(us));
        let cell = DB.with(|db| one(db, &sql));
        prop_assert_eq!(cell, vec![Some(us.to_string())]);
    }
}

#[test]
fn f64_lit_round_trips_the_edges() {
    let db = probe_db();
    let edges = [
        -0.0,
        0.0,
        f64::from_bits(1),
        f64::MIN_POSITIVE / 4.0,
        f64::MIN_POSITIVE,
        f64::MAX,
        -f64::MAX,
        0.1 + 0.2,
        1e-310,
        123456.789,
    ];
    for v in edges {
        assert_eq!(through_duckdb(&db, v).to_bits(), v.to_bits(), "{v:e}");
    }
}

#[tokio::test]
async fn infinite_bounds_write_null_with_kind() {
    let (db, store, run) = duck();
    let mut b = Batches::new();
    b.obs = ObservationBatch {
        series: vec![series()],
        target: vec![TargetId::from("units")],
        t: vec![10],
        lo: vec![5.0],
        hi: vec![f64::INFINITY],
        kind: vec![CensorKind::Right],
        obs_version: vec![[3; 16]],
        observed_at: vec![-1_000_000_000_000],
    };
    append(&store, &run, &b).await;
    let row = one(
        &db,
        "SELECT CAST(lo AS VARCHAR), CAST(hi AS VARCHAR), censor_kind, obs_version, \
         CAST(epoch_us(observed_at) AS VARCHAR), run_id FROM oxy_airdynamic.observations",
    );
    let version = hex::encode([3u8; 16]);
    let want = [
        s("5.0"),
        None,
        s("right"),
        s(&version),
        s("-1000000000000"),
        s("run-1"),
    ];
    assert_eq!(row, want);
}

#[tokio::test]
async fn zero_mass_writes_null_log_score() {
    let (db, store, run) = duck();
    let mut b = Batches::new();
    push_score(&mut b.scores, CensorKind::Exact, Some(f64::NEG_INFINITY));
    append(&store, &run, &b).await;
    let row = one(
        &db,
        "SELECT CAST(log_score AS VARCHAR), CAST(zero_mass AS VARCHAR), \
         CAST(has_dist AS VARCHAR), CAST(pit_z AS VARCHAR) FROM oxy_airdynamic.scores",
    );
    assert_eq!(row, vec![None, s("true"), s("true"), s("0.25")]);
}

#[tokio::test]
async fn append_writes_pred_recorded_at() {
    let (db, store, run) = duck();
    let mut b = Batches::new();
    push_score(&mut b.scores, CensorKind::Exact, Some(-1.25));
    append(&store, &run, &b).await;
    let row = one(
        &db,
        "SELECT CAST(epoch_us(pred_recorded_at) AS VARCHAR), \
         CAST(epoch_us(obs_observed_at) AS VARCHAR), CAST(epoch_us(scored_at) AS VARCHAR), \
         CAST(log_score AS VARCHAR), censor_kind FROM oxy_airdynamic.scores",
    );
    let want = [
        s("-1000000000001"),
        s("1734480000123456"),
        s(&run.written_at_us.to_string()),
        s("-1.25"),
        s("exact"),
    ];
    assert_eq!(row, want);
}

#[tokio::test]
async fn retraction_writes_null_metrics() {
    let (db, store, run) = duck();
    let mut b = Batches::new();
    push_score(&mut b.scores, CensorKind::Closed, None);
    append(&store, &run, &b).await;
    let row = one(
        &db,
        "SELECT CAST(residual AS VARCHAR), CAST(point AS VARCHAR), CAST(y_ref AS VARCHAR), \
         CAST(value_weight AS VARCHAR), CAST(informative AS VARCHAR), censor_kind \
         FROM oxy_airdynamic.scores",
    );
    assert_eq!(row, vec![None, None, None, None, None, s("closed")]);
}

#[tokio::test]
async fn append_refuses_phase_1b_rows_and_writes_nothing() {
    let (db, store, run) = duck();
    let mut b = Batches::new();
    b.state = StateBatch {
        series: vec![series()],
        t: vec![1],
        feature: vec![FeatureId::from("on_hand")],
        value: vec![1.0],
        available_at: vec![1],
    };
    b.actions.trust.push(TrustFlag {
        series: series(),
        target: TargetId::from("units"),
        producer_family: Arc::from("pusher"),
        level: TrustLevel::Warn,
        reason: Arc::from("drift"),
    });
    let err = store.append(&run, &b.rows()).await.expect_err("refused");
    assert!(matches!(err, PortError::Refused(_)), "{err:?}");
    let schemas = one(
        &db,
        "SELECT CAST(count(*) AS VARCHAR) FROM information_schema.schemata \
         WHERE schema_name = 'oxy_airdynamic'",
    );
    assert_eq!(schemas, vec![s("0")], "a refused append sent nothing");
}

#[tokio::test]
async fn append_chunks_past_a_thousand_rows() {
    let (db, store, run) = duck();
    let mut b = Batches::new();
    for t in 0..2345 {
        b.state.series.push(series());
        b.state.t.push(t);
        b.state.feature.push(FeatureId::from("on_hand"));
        b.state.value.push(t as f64 / 3.0);
        b.state.available_at.push(t);
    }
    append(&store, &run, &b).await;
    let row = one(
        &db,
        "SELECT CAST(count(*) AS VARCHAR), CAST(count(DISTINCT t) AS VARCHAR), \
         CAST(min(epoch_us(observed_at)) AS VARCHAR) FROM oxy_airdynamic.state_values",
    );
    let at = run.written_at_us.to_string();
    assert_eq!(row, vec![s("2345"), s("2345"), s(&at)]);
}

#[tokio::test]
async fn commit_writes_one_marker() {
    let (db, store, run) = duck();
    let info = CommitInfo {
        watermark: Some(42),
        committed_at_us: 1_734_480_000_123_456,
    };
    store.commit(&run, &info).await.expect("commit");
    let row = one(
        &db,
        "SELECT run_id, kind, source, world_kind, CAST(watermark AS VARCHAR), \
         CAST(epoch_us(committed_at) AS VARCHAR) FROM oxy_airdynamic.run_commits",
    );
    let want = [
        s("run-1"),
        s("score"),
        s("warehouse"),
        s("real"),
        s("42"),
        s("1734480000123456"),
    ];
    assert_eq!(row, want);
}

/// Two predictions over a three-level grid, with the model columns for `family`.
fn two_predictions() -> PredictionBatch {
    let model = ModelRef {
        model_id: Uuid::from_u128(0xBEEF),
        family: Arc::from("pusher"),
        version: Arc::from("v7"),
        config_hash: Arc::from("cfg-1"),
    };
    PredictionBatch {
        id: vec![[1; 16], [2; 16]],
        series: vec![series(), series()],
        target: vec![TargetId::from("units"); 2],
        t: vec![10, 11],
        issued_at: vec![5, 6],
        recorded_at: vec![7, 8],
        horizon: vec![5, 5],
        producer: vec![model.clone(), model],
        levels: vec![0.1, 0.5, 0.9],
        q: vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
        point: vec![Some(2.0), None],
        epistemic_sd: vec![None, Some(0.5)],
        prob: vec![None, None],
        backfill: vec![false, true],
        support_violation: vec![0, 3],
    }
}

#[tokio::test]
async fn append_writes_predictions_quantiles_decisions_and_checks() {
    let (db, store, run) = duck();
    let mut b = Batches::new();
    b.predictions = vec![two_predictions()];
    b.decisions = DecisionBatch {
        series: vec![series()],
        t: vec![10],
        action: vec![FeatureId::from("order")],
        recommended: vec![None],
        taken: vec![3.0],
        propensity: vec![Some(0.25)],
        arm: vec![Some(Arc::from("b"))],
        policy_version: vec![Arc::from("p1")],
        recorded_at: vec![9],
        first_seen: vec![true],
        mutated: vec![false],
    };
    b.findings.push(Finding {
        check: CheckCode::Leak,
        target: Some(TargetId::from("units")),
        producer: None,
        series: Some(series()),
        t: Some(10),
        count: 2,
        value: None,
    });
    append(&store, &run, &b).await;

    let quantiles = db
        .query_now(
            "SELECT prediction_id, CAST(level AS VARCHAR), CAST(value AS VARCHAR), \
             CAST(epoch_us(recorded_at) AS VARCHAR) FROM oxy_airdynamic.prediction_quantiles \
             ORDER BY prediction_id, level",
        )
        .expect("quantiles");
    let (a, b2) = (hex::encode([1u8; 16]), hex::encode([2u8; 16]));
    let q = |id: &str, level: &str, v: &str, at: &str| vec![s(id), s(level), s(v), s(at)];
    let want = vec![
        q(&a, "0.1", "1.0", "7"),
        q(&a, "0.5", "2.0", "7"),
        q(&a, "0.9", "3.0", "7"),
        q(&b2, "0.1", "4.0", "8"),
        q(&b2, "0.5", "5.0", "8"),
        q(&b2, "0.9", "6.0", "8"),
    ];
    assert_eq!(quantiles, want);

    let pred = one(
        &db,
        "SELECT source, model_id, producer, CAST(horizon AS VARCHAR), CAST(point AS VARCHAR), \
         CAST(epistemic_sd AS VARCHAR), CAST(backfill AS VARCHAR), \
         CAST(support_violation AS VARCHAR) FROM oxy_airdynamic.predictions WHERE t = 11",
    );
    let model_id = format!("{}", Uuid::from_u128(0xBEEF).simple());
    let want = [
        s("warehouse"),
        s(&model_id),
        s("pusher"),
        s("5"),
        None,
        s("0.5"),
        s("true"),
        s("3"),
    ];
    assert_eq!(pred, want);

    let decision = one(
        &db,
        "SELECT action, CAST(recommended AS VARCHAR), CAST(propensity AS VARCHAR), arm, \
         CAST(epoch_us(recorded_at) AS VARCHAR), CAST(first_seen AS VARCHAR) \
         FROM oxy_airdynamic.decisions",
    );
    assert_eq!(
        decision,
        vec![s("order"), None, s("0.25"), s("b"), s("9"), s("true")]
    );

    let check = one(
        &db,
        "SELECT check_code, target, producer, CAST(t AS VARCHAR), CAST(count AS VARCHAR), \
         CAST(value AS VARCHAR) FROM oxy_airdynamic.checks",
    );
    assert_eq!(
        check,
        vec![s("leak"), s("units"), None, s("10"), s("2"), None]
    );
}

/// A run on `world` whose series and producer are `text`.
fn text_batches(text: &str) -> Batches {
    let mut b = Batches::new();
    push_score(&mut b.scores, CensorKind::Exact, Some(-1.0));
    b.scores.series[0] = SeriesKey(Arc::from(text));
    b.scores.producer[0].family = Arc::from(text);
    b
}

#[tokio::test]
async fn quotes_and_backslashes_store_as_given() {
    let (db, store, mut run) = duck();
    let text = "o'x\\y";
    run.world = Arc::from(text);
    append(&store, &run, &text_batches(text)).await;
    let row = one(
        &db,
        "SELECT world, series_key, producer FROM oxy_airdynamic.scores",
    );
    assert_eq!(row, vec![s(text), s(text), s(text)]);
}

#[tokio::test]
async fn a_nul_in_text_is_refused_naming_the_field() {
    let (db, store, run) = duck();
    let err = store
        .append(&run, &text_batches("a\0b").rows())
        .await
        .expect_err("refused");
    match err {
        PortError::Refused(why) => assert!(why.contains("scores.series"), "{why}"),
        other => panic!("not refused: {other:?}"),
    }
    let mut nul_world = run.clone();
    nul_world.world = Arc::from("w\0");
    let info = CommitInfo {
        watermark: None,
        committed_at_us: 1,
    };
    let err = store.commit(&nul_world, &info).await.expect_err("refused");
    assert!(
        matches!(err, PortError::Refused(ref why) if why.contains("world")),
        "{err:?}"
    );
    let schemas = one(
        &db,
        "SELECT CAST(count(*) AS VARCHAR) FROM information_schema.schemata \
         WHERE schema_name = 'oxy_airdynamic'",
    );
    assert_eq!(schemas, vec![s("0")], "a refused write sent nothing");
}

/// A value the reader refuses as `NULL` is refused at write, naming the field, with nothing sent.
#[tokio::test]
async fn a_non_finite_value_is_refused_naming_the_field() {
    let (db, store, run) = duck();
    let mut state = Batches::new();
    state.state = StateBatch {
        series: vec![series()],
        t: vec![1],
        feature: vec![FeatureId::from("on_hand")],
        value: vec![f64::NAN],
        available_at: vec![1],
    };
    let mut decision = Batches::new();
    decision.decisions = DecisionBatch {
        series: vec![series()],
        t: vec![10],
        action: vec![FeatureId::from("order")],
        recommended: vec![None],
        taken: vec![f64::INFINITY],
        propensity: vec![None],
        arm: vec![None],
        policy_version: vec![Arc::from("p1")],
        recorded_at: vec![9],
        first_seen: vec![true],
        mutated: vec![false],
    };
    let mut quantile = Batches::new();
    let mut grid = two_predictions();
    grid.q[4] = f64::NEG_INFINITY;
    quantile.predictions = vec![grid];
    for (b, field) in [
        (&state, "state_values.value"),
        (&decision, "decisions.taken"),
        (&quantile, "prediction_quantiles.value"),
    ] {
        match store.append(&run, &b.rows()).await {
            Err(PortError::Refused(why)) => assert!(why.contains(field), "{why}"),
            other => panic!("{field}: expected Refused, got {other:?}"),
        }
    }
    let schemas = one(
        &db,
        "SELECT CAST(count(*) AS VARCHAR) FROM information_schema.schemata \
         WHERE schema_name = 'oxy_airdynamic'",
    );
    assert_eq!(schemas, vec![s("0")], "a refused write sent nothing");
}
