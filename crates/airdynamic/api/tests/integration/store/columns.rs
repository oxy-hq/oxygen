//! Every stored column of `scores`, `score_levels` and `checks`, read back with direct SQL
//! through the seam. The engine's store reads return only part of a score (its `obs_version`
//! and `pred_recorded_at`), so these columns are proved here, floats by `to_bits` and
//! microseconds exactly: a distribution row, a zero-mass row and a retraction.

use super::{Batches, duck};
use crate::duckdb_airhouse::DuckDbAirhouse;
use oxy_airdynamic::batch::{ModelRef, RunStamp, ScoreBatch, SeriesKey, TargetId};
use oxy_airdynamic::ports::store::{AirhouseStore, CommitInfo};
use oxy_airdynamic::rows::{Finding, ScoreLevels};
use oxy_airdynamic::testkit;
use oxy_airdynamic_wire::codes::{CensorKind, CheckCode, CoverState, LevelMetric, WorldKind};
use std::sync::Arc;
use uuid::Uuid;

/// What a stored cell must be: text as given, a float by its bits, or `NULL`.
#[derive(Debug, Clone)]
enum Want {
    Text(String),
    F64(f64),
    Null,
}

fn t(v: impl ToString) -> Want {
    Want::Text(v.to_string())
}

fn f(v: f64) -> Want {
    Want::F64(v)
}

fn opt_f(v: Option<f64>) -> Want {
    v.map_or(Want::Null, Want::F64)
}

fn hex(id: &[u8; 16]) -> Want {
    t(hex::encode(id))
}

fn assert_row(what: &str, got: &[Option<String>], want: &[Want]) {
    assert_eq!(got.len(), want.len(), "{what}: column count");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        match (g, w) {
            (None, Want::Null) => {}
            (Some(g), Want::Text(w)) => assert_eq!(g, w, "{what}: column {i}"),
            (Some(g), Want::F64(w)) => {
                let parsed: f64 = g.parse().expect("a float cell");
                assert_eq!(parsed.to_bits(), w.to_bits(), "{what}: column {i} ({g})");
            }
            _ => panic!("{what}: column {i} is {g:?}, want {w:?}"),
        }
    }
}

/// `cols` cast to text: timestamps by `epoch_us`, the rest as `VARCHAR`.
fn select(table: &str, cols: &[&str], order: &str) -> String {
    let cells: Vec<String> = cols
        .iter()
        .map(|c| match c.strip_prefix('@') {
            Some(ts) => format!("CAST(epoch_us({ts}) AS VARCHAR)"),
            None => format!("CAST({c} AS VARCHAR)"),
        })
        .collect();
    format!(
        "SELECT {} FROM oxy_airdynamic.{table} ORDER BY {order}",
        cells.join(", ")
    )
}

const SCORE_COLS: &[&str] = &[
    "world",
    "world_kind",
    "run_id",
    "written_at",
    "revision_id",
    "module_build_id",
    "kernel_version",
    "@scored_at",
    "prediction_id",
    "obs_version",
    "@obs_observed_at",
    "@pred_recorded_at",
    "series_key",
    "group_key",
    "target",
    "model_id",
    "producer",
    "model_version",
    "config_hash",
    "horizon",
    "@issued_at",
    "backfill",
    "settled",
    "t",
    "target_time",
    "censor_kind",
    "support_violation",
    "has_dist",
    "informative",
    "zero_mass",
    "residual",
    "pit_z",
    "log_score",
    "pit_u",
    "point",
    "value_weight",
    "y_ref",
];

fn score_stamp() -> RunStamp {
    RunStamp {
        revision: "rev-scored".into(),
        module_build: "build-scored".into(),
        kernel: Arc::from("kernel-9"),
        world_kind: WorldKind::Real,
    }
}

/// One score row: `dist` is (log score, z); a `-inf` log score is zero mass; `closed` holds
/// the placeholders the engine emits for a retraction.
fn push(s: &mut ScoreBatch, n: u8, kind: CensorKind, dist: Option<(f64, f64)>) {
    let closed = kind == CensorKind::Closed;
    s.prediction.push([n; 16]);
    s.obs_version.push([n + 100; 16]);
    s.obs_observed_at.push(-1_000_000_000_000 + i64::from(n));
    s.pred_recorded_at
        .push(4_102_444_800_000_001 + i64::from(n));
    s.series
        .push(SeriesKey::new(testkit::WORLD, "units", "o'x"));
    s.group.push(dist.map(|_| Arc::from("g-1")));
    s.target.push(TargetId::from("units"));
    s.producer.push(ModelRef {
        model_id: Uuid::from_u128(0xFEED + u128::from(n)),
        family: Arc::from("pusher"),
        version: Arc::from("v3"),
        config_hash: Arc::from("cfg-x"),
    });
    s.horizon.push(u32::MAX - u32::from(n));
    s.issued_at.push(1_734_480_000_123_456);
    s.backfill.push(n % 2 == 0);
    s.settled.push(!closed);
    s.t.push(-7 + i64::from(n));
    push_metrics(s, closed, dist);
    s.kind.push(kind);
    s.cover.credit.push(1.0);
    s.cover.state.push(CoverState::In);
    s.support_violation.push(u16::MAX - u16::from(n));
}

/// The metric columns: tricky floats on a scored row, the engine's placeholders on a
/// retraction.
fn push_metrics(s: &mut ScoreBatch, closed: bool, dist: Option<(f64, f64)>) {
    let or_zero = |v: f64| if closed { 0.0 } else { v };
    s.residual.push(or_zero(-0.0));
    s.has_dist.push(dist.is_some());
    s.z.push(dist.map(|d| d.1));
    s.informative.push(!closed);
    s.log_score.push(dist.map(|d| d.0));
    s.zero_mass
        .push(dist.is_some_and(|d| d.0 == f64::NEG_INFINITY));
    s.pit_u.push(dist.map(|_| f64::MIN_POSITIVE / 4.0));
    s.point.push(or_zero(f64::MAX));
    s.value_weight.push(dist.map(|_| 123_456.789));
    s.y_ref.push(or_zero(-f64::MAX));
}

fn scores() -> ScoreBatch {
    let mut s = ScoreBatch::empty(score_stamp());
    push(&mut s, 1, CensorKind::Exact, Some((0.1 + 0.2, 1e-310)));
    push(
        &mut s,
        2,
        CensorKind::Interval,
        Some((f64::NEG_INFINITY, -0.5)),
    );
    push(&mut s, 3, CensorKind::Closed, None);
    s.check_shape().expect("score shape");
    s
}

/// What `scores` must hold for row `i` of `s`, written by `run_id` at `at`.
fn score_want(s: &ScoreBatch, i: usize, run_id: &str, at: i64) -> Vec<Want> {
    let p = &s.producer[i];
    let closed = s.kind[i] == CensorKind::Closed;
    let kind = oxy_api_airdynamic::store::sql::censor_name(s.kind[i]);
    let mut w = vec![
        t(testkit::WORLD),
        t("real"),
        t(run_id),
        t(at),
        t("rev-scored"),
        t("build-scored"),
        t("kernel-9"),
        t(at),
        hex(&s.prediction[i]),
        hex(&s.obs_version[i]),
        t(s.obs_observed_at[i]),
        t(s.pred_recorded_at[i]),
        t(&s.series[i].0),
        s.group[i].as_deref().map_or(Want::Null, t),
        t("units"),
        t(p.model_id.simple()),
        t("pusher"),
        t("v3"),
        t("cfg-x"),
        t(s.horizon[i]),
        t(s.issued_at[i]),
        t(s.backfill[i]),
        t(s.settled[i]),
        t(s.t[i]),
        Want::Null,
        t(kind),
        t(s.support_violation[i]),
        t(s.has_dist[i]),
    ];
    if closed {
        // A retraction stores `informative` and every metric `NULL` (design §10.2).
        w.extend([Want::Null, t(s.zero_mass[i])]);
        w.extend(std::iter::repeat_n(Want::Null, 7));
        return w;
    }
    let log_score = s.log_score[i].filter(|l| l.is_finite());
    w.extend([
        t(s.informative[i]),
        t(s.zero_mass[i]),
        f(s.residual[i]),
        opt_f(s.z[i]),
        opt_f(log_score),
        opt_f(s.pit_u[i]),
        f(s.point[i]),
        opt_f(s.value_weight[i]),
        f(s.y_ref[i]),
    ]);
    w
}

fn levels() -> ScoreLevels {
    let mut l = ScoreLevels::default();
    let rows = [
        (LevelMetric::Pinball, 0.1, -0.0, None),
        (LevelMetric::Pinball, 0.9, 1e-310, None),
        (
            LevelMetric::Coverage,
            0.5,
            0.1 + 0.2,
            Some(CoverState::Indet),
        ),
    ];
    for (metric, level, value, state) in rows {
        l.prediction.push([1; 16]);
        l.obs_observed_at.push(-1_000_000_000_000 + 1);
        l.metric.push(metric);
        l.level.push(level);
        l.value.push(value);
        l.state.push(state);
    }
    l.check_shape().expect("level shape");
    l
}

fn findings() -> Vec<Finding> {
    vec![
        Finding {
            check: CheckCode::Leak,
            target: Some(TargetId::from("units")),
            producer: Some(Arc::from("pusher")),
            series: Some(SeriesKey::new(testkit::WORLD, "units", "o'x")),
            t: Some(i64::MIN),
            count: u64::MAX,
            value: Some(-0.0),
        },
        Finding {
            check: CheckCode::Closed,
            target: None,
            producer: None,
            series: None,
            t: None,
            count: 0,
            value: None,
        },
    ]
}

fn rows(db: &DuckDbAirhouse, sql: &str) -> Vec<Vec<Option<String>>> {
    db.query_now(sql).expect("select")
}

/// The run a row was written by.
struct Written<'a> {
    run_id: &'a str,
    at: i64,
}

impl Written<'_> {
    /// `world, world_kind, run_id, written_at`, then `rest`.
    fn row(&self, rest: impl IntoIterator<Item = Want>) -> Vec<Want> {
        let mut w = vec![t(testkit::WORLD), t("real"), t(self.run_id), t(self.at)];
        w.extend(rest);
        w
    }
}

fn assert_scores(db: &DuckDbAirhouse, s: &ScoreBatch, by: &Written<'_>) {
    let got = rows(db, &select("scores", SCORE_COLS, "prediction_id"));
    assert_eq!(got.len(), 3);
    for (i, g) in got.iter().enumerate() {
        assert_row(
            &format!("score {i}"),
            g,
            &score_want(s, i, by.run_id, by.at),
        );
    }
}

const LEVEL_COLS: &[&str] = &[
    "world",
    "world_kind",
    "run_id",
    "written_at",
    "prediction_id",
    "@obs_observed_at",
    "metric",
    "level",
    "value",
    "cover_state",
    "@scored_at",
];

fn assert_levels(db: &DuckDbAirhouse, l: &ScoreLevels, by: &Written<'_>) {
    let got = rows(
        db,
        &select("score_levels", LEVEL_COLS, "metric DESC, level"),
    );
    assert_eq!(got.len(), 3);
    for (i, g) in got.iter().enumerate() {
        let state = l.state[i].map_or(Want::Null, |s| {
            t(oxy_api_airdynamic::store::sql::cover_name(s))
        });
        let want = by.row([
            hex(&l.prediction[i]),
            t(l.obs_observed_at[i]),
            t(l.metric[i].as_str()),
            f(l.level[i]),
            f(l.value[i]),
            state,
            t(by.at),
        ]);
        assert_row(&format!("level {i}"), g, &want);
    }
}

const CHECK_COLS: &[&str] = &[
    "world",
    "world_kind",
    "run_id",
    "written_at",
    "check_code",
    "target",
    "producer",
    "series_key",
    "t",
    "target_time",
    "count",
    "value",
];

fn assert_checks(db: &DuckDbAirhouse, by: &Written<'_>) {
    let got = rows(db, &select("checks", CHECK_COLS, "check_code DESC"));
    assert_eq!(got.len(), 2);
    let series = format!("{}|units|o'x", testkit::WORLD);
    let leak = by.row([
        t("leak"),
        t("units"),
        t("pusher"),
        t(series),
        t(i64::MIN),
        Want::Null,
        t(i64::MAX),
        f(-0.0),
    ]);
    assert_row("leak", &got[0], &leak);
    let mut closed = by.row([t("closed")]);
    closed.extend(std::iter::repeat_n(Want::Null, 5));
    closed.extend([t(0), Want::Null]);
    assert_row("closed", &got[1], &closed);
}

#[tokio::test]
async fn every_score_level_and_check_column_is_stored() {
    let (db, store, mut run) = duck();
    run.written_at_us = 1_734_480_000_654_321;
    let mut b = Batches::new();
    b.scores = scores();
    b.levels = levels();
    findings().into_iter().for_each(|x| b.findings.push(x));
    store.append(&run, &b.rows()).await.expect("append");
    let info = CommitInfo {
        watermark: Some(3),
        committed_at_us: 9,
    };
    store.commit(&run, &info).await.expect("commit");
    let by = Written {
        run_id: &run.run_id,
        at: run.written_at_us,
    };
    assert_scores(&db, &b.scores, &by);
    assert_levels(&db, &b.levels, &by);
    assert_checks(&db, &by);
}
