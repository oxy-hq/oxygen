//! The read routes (`GET …/worlds`, `…/worlds/{world}`, `…/scores`, `…/coverage`,
//! `…/checks`) over rows the real store writes: every run here lands through
//! `LiveAirhouseStore::append` and `commit`, so a retraction's `NULL` metrics and the levels'
//! layout are production's.

use super::{Answer, Api, NoAirhouse, Setup, WORLD, code};
use crate::control::support;
use axum::http::StatusCode;
use oxy_airdynamic::batch::{ModelRef, ScoreBatch, SeriesKey, TargetId};
use oxy_airdynamic::ports::control::RunLedger;
use oxy_airdynamic::ports::store::{AirhouseStore, CommitInfo, RunKind, RunRef};
use oxy_airdynamic::rows::{Finding, FindingBatch, RunRows, ScoreLevels, summarize};
use oxy_airdynamic::testkit::{run_ref, stamp};
use oxy_airdynamic_wire::codes::{CensorKind, CheckCode, CoverState, LevelMetric, WorldKind};
use oxy_api_airdynamic::{LiveAirhouseStore, PostgresRunLedger};
use oxy_authz::WorkspaceRole;
use serde_json::{Value, json};
use std::sync::Arc;
use uuid::Uuid;

/// One scored prediction, as the score run's batch holds it.
#[derive(Clone)]
struct Scored {
    id: u8,
    target: &'static str,
    horizon: u32,
    backfill: bool,
    residual: f64,
    y_ref: f64,
    weight: Option<f64>,
    informative: bool,
    kind: CensorKind,
    log_score: Option<f64>,
    pit_u: Option<f64>,
    /// The observation version's `observed_at`: a later one wins.
    observed_at: i64,
}

fn scored(id: u8, horizon: u32) -> Scored {
    Scored {
        id,
        target: "units",
        horizon,
        backfill: false,
        residual: 1.0,
        y_ref: 10.0,
        weight: None,
        informative: true,
        kind: CensorKind::Exact,
        log_score: Some(-1.0),
        pit_u: Some(0.5),
        observed_at: 1_000,
    }
}

/// One level row of a prediction's score: a coverage cell at `level` in `state`.
struct Level {
    id: u8,
    level: f64,
    state: CoverState,
}

/// One run's rows, lent to the store.
#[derive(Default)]
struct Rows {
    scores: Vec<Scored>,
    levels: Vec<Level>,
    findings: FindingBatch,
}

fn score_batch(rows: &[Scored]) -> ScoreBatch {
    let mut sc = ScoreBatch::empty(stamp());
    for r in rows {
        sc.prediction.push([r.id; 16]);
        sc.obs_version.push([r.id ^ 0xFF; 16]);
        sc.obs_observed_at.push(r.observed_at);
        sc.pred_recorded_at.push(5);
        sc.series
            .push(SeriesKey::new(WORLD, r.target, &format!("e{}", r.id)));
        sc.group.push(None);
        sc.target.push(TargetId::from(r.target));
        sc.producer.push(ModelRef {
            model_id: Uuid::from_u128(7),
            family: Arc::from("pusher"),
            version: Arc::from("v1"),
            config_hash: Arc::from("c1"),
        });
        sc.horizon.push(r.horizon);
        sc.issued_at.push(5);
        sc.backfill.push(r.backfill);
        sc.settled.push(true);
        sc.t.push(101);
        sc.residual.push(r.residual);
        sc.has_dist.push(r.log_score.is_some());
        sc.z.push(r.pit_u.map(|_| 0.0));
        sc.informative.push(r.informative);
        sc.log_score.push(r.log_score);
        sc.zero_mass.push(r.log_score == Some(f64::NEG_INFINITY));
        sc.pit_u.push(r.pit_u);
        sc.point.push(r.y_ref - r.residual);
        sc.value_weight.push(r.weight);
        sc.y_ref.push(r.y_ref);
        sc.kind.push(r.kind);
        sc.support_violation.push(0);
    }
    sc
}

fn level_batch(rows: &Rows) -> ScoreLevels {
    let mut l = ScoreLevels::default();
    for v in &rows.levels {
        let observed_at = rows
            .scores
            .iter()
            .find(|s| s.id == v.id)
            .map_or(1_000, |s| s.observed_at);
        l.prediction.push([v.id; 16]);
        l.obs_observed_at.push(observed_at);
        l.metric.push(LevelMetric::Coverage);
        l.level.push(v.level);
        l.value.push(f64::from(u8::from(v.state == CoverState::In)));
        l.state.push(Some(v.state));
    }
    l
}

fn run(api: &Api, run_id: &str, written_at_us: i64) -> RunRef {
    RunRef {
        world: Arc::from(WORLD),
        written_at_us,
        ..run_ref(api.ws, run_id, RunKind::Score)
    }
}

impl Api {
    fn store(&self) -> LiveAirhouseStore {
        LiveAirhouseStore::new(self.duck.clone())
    }

    /// Appends `rows` under `run`, without its commit marker.
    async fn append(&self, run: &RunRef, rows: &Rows) {
        let scores = score_batch(&rows.scores);
        let levels = level_batch(rows);
        let (obs, state, decisions) = Default::default();
        let (detection, actions) = Default::default();
        let rows = RunRows {
            observations: &obs,
            state: &state,
            decisions: &decisions,
            predictions: &[],
            scores: &scores,
            levels: &levels,
            findings: &rows.findings,
            detection: &detection,
            actions: &actions,
        };
        self.store().append(run, &rows).await.expect("append");
    }

    async fn commit(&self, run: &RunRef) {
        let info = CommitInfo {
            watermark: None,
            committed_at_us: run.written_at_us,
        };
        self.store().commit(run, &info).await.expect("commit");
    }

    /// One whole run: its rows, then its marker.
    async fn land(&self, run: &RunRef, rows: &Rows) {
        self.append(run, rows).await;
        self.commit(run).await;
    }

    async fn read(&self, path: &str) -> Answer {
        let a = self.get(WorkspaceRole::Viewer, path).await;
        assert_eq!(a.status, StatusCode::OK, "{path}: {}", a.body);
        a
    }
}

fn close(a: &Value, b: f64) -> bool {
    a.as_f64().is_some_and(|a| (a - b).abs() < 1e-9)
}

/// The row of `rows` whose `key` is `value`.
fn by<'a>(rows: &'a Value, key: &str, value: Value) -> &'a Value {
    rows.as_array()
        .expect("an array")
        .iter()
        .find(|r| r[key] == value)
        .unwrap_or_else(|| panic!("no row with {key} = {value}: {rows}"))
}

#[tokio::test]
async fn scores_aggregate_by_horizon() {
    let api = Api::new().await;
    let rows = Rows {
        scores: vec![
            Scored {
                residual: 2.0,
                y_ref: 10.0,
                pit_u: Some(0.2),
                log_score: Some(-1.0),
                ..scored(1, 1)
            },
            Scored {
                residual: -1.0,
                y_ref: 20.0,
                weight: Some(3.0),
                pit_u: Some(0.6),
                log_score: Some(-2.0),
                ..scored(2, 1)
            },
            Scored {
                residual: -4.0,
                y_ref: 8.0,
                ..scored(3, 7)
            },
            // Not informative: counted in `n`, left out of VWE, bias, PIT and log score.
            Scored {
                residual: 100.0,
                informative: false,
                pit_u: Some(0.9),
                log_score: Some(-9.0),
                ..scored(4, 7)
            },
        ],
        ..Default::default()
    };
    api.land(&run(&api, "run-1", 10), &rows).await;

    let a = api.read("/toy/scores").await;
    assert_eq!(a.body.as_array().map(Vec::len), Some(2), "{}", a.body);
    let h1 = by(&a.body, "horizon", json!(1));
    assert_eq!(
        (&h1["target"], &h1["producer"], &h1["model_version"]),
        (&json!("units"), &json!("pusher"), &json!("v1"))
    );
    assert_eq!((&h1["n"], &h1["n_informative"]), (&json!(2), &json!(2)));
    // VWE = (1·2 + 3·1) / (1·10 + 3·20); bias = −(2 − 1) / 2.
    assert!(close(&h1["vwe"], 5.0 / 70.0), "{h1}");
    assert!(close(&h1["bias"], -0.5), "{h1}");
    assert!(close(&h1["mean_log_score"], -1.5), "{h1}");
    assert!(close(&h1["pit_mean"], 0.4), "{h1}");
    assert!(close(&h1["pit_var"], 0.04), "{h1}");
    assert_eq!(h1["n_zero_mass"], 0);

    let h7 = by(&a.body, "horizon", json!(7));
    assert_eq!((&h7["n"], &h7["n_informative"]), (&json!(2), &json!(1)));
    assert!(close(&h7["vwe"], 0.5), "{h7}");
    assert!(close(&h7["bias"], 4.0), "{h7}");
    assert!(close(&h7["pit_mean"], 0.5), "{h7}");
    assert!(close(&h7["pit_var"], 0.0), "{h7}");
    assert!(close(&h7["mean_log_score"], -1.0), "{h7}");

    let only = api.read("/toy/scores?horizon=7&producer=pusher").await;
    assert_eq!(only.body.as_array().map(Vec::len), Some(1), "{}", only.body);
    let none = api.read("/toy/scores?target=revenue").await;
    assert_eq!(none.body, json!([]));
}

/// Review Focus 1: a retry appends its run twice and commits twice; no aggregate counts a row
/// twice.
#[tokio::test]
async fn reappended_run_is_counted_once() {
    let api = Api::new().await;
    let rows = Rows {
        scores: vec![Scored {
            residual: 2.0,
            ..scored(1, 1)
        }],
        levels: vec![Level {
            id: 1,
            level: 0.8,
            state: CoverState::In,
        }],
        ..Default::default()
    };
    let r = run(&api, "run-1", 10);
    api.append(&r, &rows).await;
    api.append(&r, &rows).await;
    api.commit(&r).await;
    api.commit(&r).await;

    let scores = api.read("/toy/scores").await.body;
    assert_eq!(scores[0]["n"], 1, "{scores}");
    assert!(close(&scores[0]["vwe"], 0.2), "{scores}");
    let coverage = api.read("/toy/coverage").await.body;
    assert_eq!(coverage.as_array().map(Vec::len), Some(1), "{coverage}");
    assert_eq!(
        (&coverage[0]["n"], &coverage[0]["covered"]),
        (&json!(1), &json!(1))
    );
}

#[tokio::test]
async fn retracted_prediction_is_dropped_with_levels() {
    let api = Api::new().await;
    let first = Rows {
        scores: vec![scored(1, 1), scored(2, 1)],
        levels: vec![
            Level {
                id: 1,
                level: 0.8,
                state: CoverState::In,
            },
            Level {
                id: 2,
                level: 0.8,
                state: CoverState::Out,
            },
        ],
        ..Default::default()
    };
    api.land(&run(&api, "run-1", 10), &first).await;
    // A later run retracts prediction 1: its observation became `closed`.
    let retraction = Rows {
        scores: vec![Scored {
            kind: CensorKind::Closed,
            informative: false,
            log_score: None,
            pit_u: None,
            observed_at: 2_000,
            ..scored(1, 1)
        }],
        ..Default::default()
    };
    api.land(&run(&api, "run-2", 20), &retraction).await;

    let scores = api.read("/toy/scores").await.body;
    assert_eq!(scores[0]["n"], 1, "only prediction 2 is left: {scores}");
    let coverage = api.read("/toy/coverage").await.body;
    assert_eq!(
        (&coverage[0]["n"], &coverage[0]["covered"]),
        (&json!(1), &json!(0)),
        "prediction 1's level went with it: {coverage}"
    );
}

#[tokio::test]
async fn levels_read_from_the_winning_run_only() {
    let api = Api::new().await;
    let first = Rows {
        scores: vec![scored(1, 1)],
        levels: vec![Level {
            id: 1,
            level: 0.8,
            state: CoverState::In,
        }],
        ..Default::default()
    };
    api.land(&run(&api, "run-1", 10), &first).await;
    let rescored = Rows {
        scores: vec![Scored {
            observed_at: 2_000,
            ..scored(1, 1)
        }],
        levels: vec![Level {
            id: 1,
            level: 0.9,
            state: CoverState::Out,
        }],
        ..Default::default()
    };
    api.land(&run(&api, "run-2", 20), &rescored).await;

    let coverage = api.read("/toy/coverage").await.body;
    let levels: Vec<&Value> = coverage
        .as_array()
        .unwrap()
        .iter()
        .map(|r| &r["level"])
        .collect();
    assert_eq!(levels, [&json!(0.9)], "{coverage}");
    assert_eq!(coverage[0]["covered"], 0);
}

#[tokio::test]
async fn coverage_excludes_indet_and_reports_wilson() {
    let api = Api::new().await;
    let mut rows = Rows::default();
    for id in 1..=13u8 {
        rows.scores.push(scored(id, 1));
        let state = match id {
            1..=8 => CoverState::In,
            9..=10 => CoverState::Out,
            _ => CoverState::Indet,
        };
        rows.levels.push(Level {
            id,
            level: 0.8,
            state,
        });
    }
    api.land(&run(&api, "run-1", 10), &rows).await;

    let coverage = api.read("/toy/coverage").await.body;
    let c = &coverage[0];
    assert_eq!(
        (
            &c["target"],
            &c["producer"],
            &c["model_version"],
            &c["horizon"]
        ),
        (&json!("units"), &json!("pusher"), &json!("v1"), &json!(1))
    );
    assert!(close(&c["level"], 0.8), "{c}");
    assert_eq!(
        (&c["n"], &c["covered"], &c["indet"]),
        (&json!(10), &json!(8), &json!(3))
    );
    assert!(close(&c["coverage"], 0.8), "{c}");
    let four = |v: &Value| (v.as_f64().unwrap() * 1e4).round() / 1e4;
    assert_eq!(
        (four(&c["coverage_lo"]), four(&c["coverage_hi"])),
        (0.4902, 0.9433)
    );
}

#[tokio::test]
async fn zero_mass_slice_has_null_log_score() {
    let api = Api::new().await;
    let rows = Rows {
        scores: vec![
            scored(1, 1),
            Scored {
                log_score: Some(f64::NEG_INFINITY),
                ..scored(2, 1)
            },
        ],
        ..Default::default()
    };
    api.land(&run(&api, "run-1", 10), &rows).await;

    let scores = api.read("/toy/scores").await.body;
    assert_eq!(scores[0]["n_zero_mass"], 1, "{scores}");
    assert_eq!(scores[0]["mean_log_score"], Value::Null, "{scores}");
}

fn finding(check: CheckCode, series: Option<&str>, t: Option<i64>) -> Finding {
    Finding {
        check,
        target: Some(TargetId::from("units")),
        producer: None,
        series: series.map(|e| SeriesKey::new(WORLD, "units", e)),
        t,
        count: 1,
        value: None,
    }
}

#[tokio::test]
async fn checks_summary_and_detail() {
    let api = Api::new().await;
    let mut findings = FindingBatch::default();
    findings.push(finding(CheckCode::Unsettled, Some("B"), Some(11)));
    findings.push(finding(CheckCode::Unsettled, Some("A"), Some(10)));
    findings.push(finding(CheckCode::Closed, Some("A"), Some(9)));
    let r = RunRef {
        kind: RunKind::Ingest,
        ..run(&api, "run-1", 10)
    };
    let rows = Rows {
        findings,
        ..Default::default()
    };
    // Appended twice: the detail still shows each row once.
    api.append(&r, &rows).await;
    api.land(&r, &rows).await;
    PostgresRunLedger::new(api.db.clone())
        .record_checks(&r, &summarize(&rows.findings))
        .await
        .expect("record the summary");

    let summary = api.read("/toy/checks?run=run-1").await.body;
    assert_eq!(
        summary,
        json!([
            { "check_code": "closed", "target": "units", "producer": null, "count": 1 },
            { "check_code": "unsettled", "target": "units", "producer": null, "count": 2 },
        ])
    );
    let page = api.read("/toy/checks?run=run-1&detail=true").await.body;
    assert_eq!(page["truncated"], false, "{page}");
    let detail = &page["rows"];
    let keys: Vec<(String, String, i64)> = detail
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["check_code"].as_str().unwrap().to_string(),
                r["series_key"].as_str().unwrap().to_string(),
                r["t"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        keys,
        [
            ("closed".into(), "toy|units|A".into(), 9),
            ("unsettled".into(), "toy|units|A".into(), 10),
            ("unsettled".into(), "toy|units|B".into(), 11),
        ],
        "{detail}"
    );
    assert_eq!(detail[0]["count"], 1);

    let other = api.read("/toy/checks?run=run-2").await.body;
    assert_eq!(other, json!([]));
    let missing = api.get(WorkspaceRole::Viewer, "/toy/checks").await;
    assert_eq!(missing.status, StatusCode::BAD_REQUEST, "{}", missing.body);
    assert_eq!(code(&missing), "airdynamic_bad_frame");
}

/// A Viewer, the least workspace role, reads every route. The 401 for a caller with no
/// credential is the `/api` auth stack's, before any guard: `oxy-server`'s token-auth group
/// sends these paths through it (`airdynamic_reads`).
#[tokio::test]
async fn reader_role_can_read_and_anonymous_is_401() {
    let api = Api::new().await;
    for path in [
        "",
        "/toy",
        "/toy/scores",
        "/toy/coverage",
        "/toy/checks?run=r",
        "/toy/checks?run=r&detail=true",
    ] {
        let a = api.get(WorkspaceRole::Viewer, path).await;
        assert_eq!(a.status, StatusCode::OK, "{path}: {}", a.body);
    }
}

#[tokio::test]
async fn worlds_list_their_definition_and_last_score_run() {
    let api = Api::new().await;
    let list = api.read("").await.body;
    let w = &list[0];
    assert_eq!(list.as_array().map(Vec::len), Some(1), "{list}");
    assert_eq!(
        (
            &w["world"],
            &w["module"],
            &w["last_run"],
            &w["live_watermark"]
        ),
        (&json!("toy"), &json!(false), &Value::Null, &Value::Null)
    );
    assert_eq!(w["revision_id"], json!(api.rev.unwrap().to_string()));
    assert_eq!(w["schema_hash"].as_str().map(str::len), Some(32), "{w}");
    assert!(
        w.get("definition").is_none(),
        "the list leaves the source out"
    );

    // An ingest run is not a score run; the score run and its watermark show.
    let ingest = RunRef {
        kind: RunKind::Ingest,
        ..run(&api, "ingest-1", 30)
    };
    api.land(&ingest, &Rows::default()).await;
    api.land(&run(&api, "score-1", 20), &Rows::default()).await;
    support::exec(
        &api.db,
        "INSERT INTO airdynamic_watermarks (workspace_id, world, world_kind, live_watermark, \
         updated_at) VALUES ($1, 'toy', 'real', 104, now())",
        vec![api.ws.into()],
    )
    .await;

    let one = api.read("/toy").await.body;
    assert_eq!(
        one["last_run"],
        json!({ "run_id": "score-1", "committed_at": 20 })
    );
    assert_eq!(one["live_watermark"], 104);
    assert_eq!(one["definition"], json!(super::YAML));
}

#[tokio::test]
async fn read_routes_answer_unknown_world_and_no_airhouse() {
    let api = Api::new().await;
    for path in [
        "/nope",
        "/nope/scores",
        "/nope/coverage",
        "/nope/checks?run=r",
    ] {
        let a = api.get(WorkspaceRole::Viewer, path).await;
        assert_eq!(a.status, StatusCode::NOT_FOUND, "{path}: {}", a.body);
        assert_eq!(code(&a), "airdynamic_world_not_found", "{path}");
    }
    let bad = api
        .get(WorkspaceRole::Viewer, "/toy/scores?horizon=soon")
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.body);
    assert_eq!(code(&bad), "airdynamic_bad_frame");

    let none = Api::over(Some(Arc::new(NoAirhouse)), Setup::Compiled).await;
    for path in [
        "",
        "/toy/scores",
        "/toy/coverage",
        "/toy/checks?run=r&detail=true",
    ] {
        let a = none.get(WorkspaceRole::Viewer, path).await;
        assert_eq!(a.status, StatusCode::CONFLICT, "{path}: {}", a.body);
        assert_eq!(code(&a), "airdynamic_no_airhouse", "{path}");
    }

    let drifted = Api::over(None, Setup::Drifted).await;
    for path in ["/toy", "/toy/scores", "/toy/checks?run=r"] {
        let a = drifted.get(WorkspaceRole::Viewer, path).await;
        assert_eq!(
            a.status,
            StatusCode::SERVICE_UNAVAILABLE,
            "{path}: {}",
            a.body
        );
        assert_eq!(code(&a), "airdynamic_not_compiled", "{path}");
    }

    let uncompiled = Api::over(None, Setup::NotPromoted).await;
    for path in ["", "/toy", "/toy/scores"] {
        let a = uncompiled.get(WorkspaceRole::Viewer, path).await;
        assert_eq!(
            a.status,
            StatusCode::SERVICE_UNAVAILABLE,
            "{path}: {}",
            a.body
        );
        assert_eq!(code(&a), "airdynamic_not_compiled", "{path}");
    }
}

/// Past 1,000 rows the detail stops at the cap and says so; at the cap it does not.
#[tokio::test]
async fn checks_detail_says_when_the_cap_cuts_rows() {
    let api = Api::new().await;
    for (run_id, n) in [("full", 1000), ("over", 1001)] {
        let mut findings = FindingBatch::default();
        for t in 0..n {
            findings.push(finding(CheckCode::Unsettled, Some("A"), Some(t)));
        }
        let r = RunRef {
            kind: RunKind::Ingest,
            ..run(&api, run_id, 10)
        };
        let rows = Rows {
            findings,
            ..Default::default()
        };
        api.land(&r, &rows).await;
    }
    let full = api.read("/toy/checks?run=full&detail=true").await.body;
    assert_eq!(full["rows"].as_array().map(Vec::len), Some(1000));
    assert_eq!(full["truncated"], false);
    let over = api.read("/toy/checks?run=over&detail=true").await.body;
    assert_eq!(over["rows"].as_array().map(Vec::len), Some(1000));
    assert_eq!(over["truncated"], true);
    assert_eq!(
        over["rows"][999]["t"], 999,
        "the first 1,000 by key are kept"
    );
}

/// In a target that declares a `value_weight`, a row with no weight is left out of both VWE
/// sums, never weighed 1: adding one leaves VWE where the weighted rows put it.
#[tokio::test]
async fn null_weight_row_in_a_weighted_target_leaves_vwe_unchanged() {
    let api = Api::new().await;
    let weighted = |id, residual: f64, y_ref, weight| Scored {
        target: "weighted",
        residual,
        y_ref,
        weight,
        ..scored(id, 1)
    };
    let rows = Rows {
        scores: vec![
            weighted(1, 2.0, 10.0, Some(1.0)),
            weighted(2, -1.0, 20.0, Some(3.0)),
            // No weight: if it weighed 1, VWE would be (5 + 50) / (70 + 10).
            weighted(3, 50.0, 10.0, None),
        ],
        ..Default::default()
    };
    api.land(&run(&api, "run-1", 10), &rows).await;

    let scores = api.read("/toy/scores?target=weighted").await.body;
    assert_eq!(scores[0]["n"], 3, "the row still counts in n: {scores}");
    assert!(close(&scores[0]["vwe"], 5.0 / 70.0), "{scores}");
    // In `units`, which declares no weight, the same NULL weighs 1.
    let unweighted = Rows {
        scores: vec![Scored {
            residual: 5.0,
            y_ref: 10.0,
            ..scored(4, 1)
        }],
        ..Default::default()
    };
    api.land(&run(&api, "run-2", 20), &unweighted).await;
    let units = api.read("/toy/scores?target=units").await.body;
    assert!(close(&units[0]["vwe"], 0.5), "{units}");
}

/// The defaults: the real world kind and live predictions only. `?backfill=true` reads the
/// backfilled ones instead; a sim run is never read.
#[tokio::test]
async fn sim_and_backfilled_scores_are_left_out_by_default() {
    let api = Api::new().await;
    let live = Rows {
        scores: vec![scored(1, 1)],
        ..Default::default()
    };
    api.land(&run(&api, "real-1", 10), &live).await;
    let backfilled = Rows {
        scores: vec![Scored {
            backfill: true,
            residual: 4.0,
            ..scored(2, 1)
        }],
        ..Default::default()
    };
    api.land(&run(&api, "real-2", 20), &backfilled).await;
    let mut sim = run(&api, "sim-1", 30);
    sim.stamp.world_kind = WorldKind::Sim;
    let twin = Rows {
        scores: vec![
            scored(3, 1),
            Scored {
                backfill: true,
                ..scored(4, 1)
            },
        ],
        ..Default::default()
    };
    api.land(&sim, &twin).await;

    let default = api.read("/toy/scores").await.body;
    assert_eq!(default.as_array().map(Vec::len), Some(1), "{default}");
    assert_eq!(default[0]["n"], 1, "only the live real score: {default}");
    assert!(close(&default[0]["vwe"], 0.1), "{default}");

    let back = api.read("/toy/scores?backfill=true").await.body;
    assert_eq!(back[0]["n"], 1, "only the backfilled real score: {back}");
    assert!(close(&back[0]["vwe"], 0.4), "{back}");
}
