//! The executor's pure parts: caps, how a run ends, progress, what is stored, what pins a
//! run. The run against a database is `tests/integration/decision_lifecycle.rs`.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use oxy_decision::module::{BusinessLogicBatch, BusinessLogicOut};
use oxy_decision::{
    Budgets, Candidate, DecisionError, Frame, InputError, InputSource, Module, ModuleError,
    NoHooks, PolicyBatch, Rng, RunInput, Stop, optimize,
};
use oxy_surface_core::decision_seam::DecisionCallError;
use serde_json::json;

use super::super::caps::{self, Caps, ServerCaps, Work, effective};
use super::super::codec;
use super::super::definition::hash_json;
use super::super::engine::{
    Circumstances, Ending, EngineError, WALL_TIME, WALL_TIME_NOTHING, ending, evaluate_batches,
};
use super::super::hooks::stop_reason;
use super::super::payload::{DecisionRunPayload, Mode, RequestBudgets, RunEnvironment};
use super::spec;

#[test]
fn decision_server_caps_default_and_read_the_environment() {
    let none = ServerCaps::from_lookup(|_| None);
    assert_eq!(none, ServerCaps::default());
    assert_eq!(
        (none.max_cells, none.wall_secs, none.heap_mb),
        (5_000_000_000, 3600, 1024)
    );
    assert_eq!(
        (none.max_rows_per_batch, none.max_in_flight_per_workspace),
        (1_000_000, 4)
    );
    let set = ServerCaps::from_lookup(|k| match k {
        "OXY_DECISION_MAX_CELLS" => Some("12".into()),
        "OXY_DECISION_WALL_SECS" => Some("not a number".into()),
        _ => None,
    });
    assert_eq!(set.max_cells, 12);
    assert_eq!(
        set.wall_secs, 3600,
        "an unparseable value keeps the default"
    );
}

#[test]
fn decision_effective_caps_are_the_lowest_of_server_file_and_request() {
    let server = ServerCaps::default();
    let file = oxy_decision::file::Limits {
        max_cells: Some(1_000),
        wall_seconds: Some(9_999_999),
        heap_mb: Some(256),
    };
    let req = RequestBudgets {
        max_cells: Some(5_000),
        wall_seconds: Some(60),
    };
    let caps = effective(server, Some(file), req);
    assert_eq!(caps.max_cells, 1_000, "the file's is lowest");
    assert_eq!(caps.wall_secs, 60, "the request's is lowest");
    assert_eq!(caps.heap_mb, 256);
    let raised = effective(
        server,
        None,
        RequestBudgets {
            max_cells: Some(u64::MAX),
            wall_seconds: None,
        },
    );
    assert_eq!(
        raised.max_cells, server.max_cells,
        "a request never raises a cap"
    );
}

fn caps(max_cells: u64) -> Caps {
    Caps {
        max_cells,
        wall_secs: 60,
        heap_mb: 64,
        max_rows_per_batch: 1000,
        max_detail_values: u64::MAX,
    }
}

#[test]
fn decision_over_cap_refusal_names_every_number() {
    let spec = spec();
    let work = Work {
        entities: 10,
        mode: Mode::Evaluate,
        candidates: 1,
        keep_detail: false,
        current: None,
    };
    // 10 entities × 3 scenarios × 12 steps × 2 candidates = 720.
    assert!(caps::check(&spec, &work, &caps(720)).is_ok());
    let refusal = caps::check(&spec, &work, &caps(719)).unwrap_err().0;
    assert_eq!(
        refusal,
        "run refused: 10 entities × 3 scenarios × 12 steps × 2 candidates = 720 cells, \
         over the budget of 719"
    );
}

struct Panics;
impl Module for Panics {
    fn policy(&mut self, _: &str, _: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        panic!("a refused run never calls its module")
    }
    fn business_logic(
        &mut self,
        _: &str,
        _: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        panic!("a refused run never calls its module")
    }
}
impl InputSource for Panics {
    fn path(
        &self,
        _: &str,
        _: &str,
        _: u32,
        _: &mut Rng,
        _: usize,
    ) -> Result<Vec<f64>, InputError> {
        panic!("a refused run never samples")
    }
}

/// The executor's count is the engine's: both refuse an optimize run with the same numbers
/// (here 2 entities × 3 × 12 × (36 grid + 6 baseline and top re-scored on fresh scenarios
/// + 1 baseline re-run + 5 top re-run) with detail).
#[test]
fn decision_cap_check_counts_optimize_as_the_engine_does() {
    let mut spec = spec();
    spec.history = None;
    let entities = vec!["A".to_string(), "B".to_string()];
    let work = Work {
        entities: 2,
        mode: Mode::Optimize,
        candidates: 0,
        keep_detail: true,
        current: None,
    };
    let ours = caps::check(&spec, &work, &caps(1)).unwrap_err().0;
    let initial = codec::initial_state_from_json(
        &spec,
        &entities,
        &json!({ "state": { "warehouse": [1, 1], "fba_stock": [1, 1] } }),
    )
    .unwrap();
    let mut module = Panics;
    let input = RunInput {
        rows: None,
        spec: &spec,
        entities,
        initial,
        inputs: BTreeMap::from([
            (
                "demand".to_string(),
                Box::new(Panics) as Box<dyn InputSource>,
            ),
            (
                "lead_days".to_string(),
                Box::new(Panics) as Box<dyn InputSource>,
            ),
        ]),
        module: &mut module,
        external_coefficients: BTreeMap::new(),
        current: None,
        overrides: vec![],
        entity_live: vec![],
        budgets: Budgets {
            max_cells: 1,
            max_rows_per_batch: 1000,
        },
        hooks: &mut NoHooks,
    };
    let engine = optimize(input, true).unwrap_err();
    assert!(
        matches!(engine, DecisionError::OverBudget { candidates: 48, .. }),
        "{engine}"
    );
    assert_eq!(ours, engine.to_string());
}

#[test]
fn decision_stop_prefers_cancel_then_wall_time() {
    let now = Instant::now();
    let later = now + Duration::from_secs(60);
    assert_eq!(stop_reason(false, later, now), None);
    assert_eq!(stop_reason(false, now, now), Some(Stop::WallTime));
    assert_eq!(stop_reason(true, now, now), Some(Stop::Cancelled));
    assert_eq!(stop_reason(true, later, now), Some(Stop::Cancelled));
}

fn stopped(e: DecisionCallError) -> Result<super::super::engine::EngineEnd, EngineError> {
    Err(EngineError::Engine(DecisionError::Module(ModuleError {
        export: "policy".into(),
        t: 3,
        why: e.to_string(),
        row: None,
    })))
}

/// A module the run stopped (Terminated, then Gone) ends cancelled after a cancel and
/// partial after wall time; the same error with neither is a failure.
#[test]
fn decision_a_stopped_module_is_not_a_failed_run() {
    let cancelled = Circumstances {
        cancelled: true,
        ..Default::default()
    };
    let late = Circumstances {
        past_deadline: true,
        ..Default::default()
    };
    for e in [DecisionCallError::Terminated, DecisionCallError::Gone] {
        assert_eq!(ending(&stopped(e.clone()), cancelled), Ending::Cancelled);
        match ending(&stopped(e.clone()), late) {
            Ending::Partial(reason) => assert!(reason.starts_with(WALL_TIME), "{reason}"),
            other => panic!("expected partial, got {other:?}"),
        }
        assert!(matches!(
            ending(&stopped(e), Circumstances::default()),
            Ending::Failed(_)
        ));
    }
    let threw = stopped(DecisionCallError::Thrown {
        export: "policy".into(),
        row: None,
        why: "bad".into(),
    });
    assert!(
        matches!(ending(&threw, cancelled), Ending::Failed(_)),
        "a module's own error is a failure even while a cancel is in flight"
    );
    let crashed = Circumstances {
        crashed: true,
        ..cancelled
    };
    assert_eq!(
        ending(&stopped(DecisionCallError::Gone), crashed),
        Ending::Crashed
    );
    let engine_cancel = Err(EngineError::Engine(DecisionError::Cancelled { t: 1 }));
    assert_eq!(ending(&engine_cancel, cancelled), Ending::Cancelled);
    assert_eq!(WALL_TIME_NOTHING, "wall_time: no batch finished");
}

#[test]
fn decision_evaluate_batches_split_as_the_step_loop_does() {
    // 2 entities × 4 scenarios = 8 rows per candidate.
    assert_eq!(evaluate_batches(2, 4, 3, 8), 3, "one candidate per batch");
    assert_eq!(evaluate_batches(2, 4, 3, 16), 2, "two per batch: 2 + 1");
    assert_eq!(evaluate_batches(2, 4, 3, 1000), 1);
    assert_eq!(
        evaluate_batches(2, 4, 3, 4),
        6,
        "each candidate's scenarios split in 2"
    );
    assert_eq!(
        evaluate_batches(2, 4, 3, 1),
        12,
        "one scenario per batch, at least"
    );
    assert_eq!(evaluate_batches(0, 4, 3, 8), 0);
}

#[test]
fn decision_hashes_ignore_key_order() {
    let a = json!({ "state": { "x": [1, 2], "y": [3] }, "attributes": {} });
    let b = json!({ "attributes": {}, "state": { "y": [3], "x": [1, 2] } });
    assert_eq!(hash_json(&a), hash_json(&b));
    assert_ne!(
        hash_json(&a),
        hash_json(&json!({ "state": { "x": [2, 1], "y": [3] } }))
    );
    assert_eq!(hash_json(&a).len(), 64);
}

#[test]
fn decision_payload_defaults_to_production_without_detail() {
    let p: DecisionRunPayload = serde_json::from_value(json!({
        "run_id": uuid::Uuid::nil(), "workspace_id": uuid::Uuid::nil(),
        "org_id": uuid::Uuid::nil(), "revision_id": uuid::Uuid::nil(),
        "decision_name": "restock", "mode": "optimize",
    }))
    .unwrap();
    assert_eq!(p.environment, RunEnvironment::Production);
    assert!(!p.keep_detail && p.candidates.is_empty());
    assert_eq!(p.budgets, RequestBudgets::default());
    let staging: RunEnvironment = serde_json::from_value(json!("staging")).unwrap();
    assert_eq!(staging.as_str(), "staging");
}

fn result(scenarios_scored: usize) -> oxy_decision::CandidateResult {
    oxy_decision::CandidateResult {
        candidate: Candidate::from([("ship_qty".to_string(), 150.0)]),
        score: oxy_decision::Score {
            value: Some(-3.0),
            feasible: true,
            violations: vec![],
        },
        metrics: BTreeMap::new(),
        vs_baseline: vec![],
        scenarios_scored,
        holdout: None,
        holdout_infeasible: false,
    }
}

/// Ruling R10: a candidate no scenario scored is not a result, so it is not stored.
#[test]
fn decision_unscored_candidates_are_not_stored() {
    use super::super::results::candidate;
    let spec = spec();
    assert!(candidate(&spec, &result(0), 1, "top").unwrap().is_none());
    let row = candidate(&spec, &result(2), 1, "top").unwrap().unwrap();
    assert_eq!(row.parameters, json!({ "ship_qty": 150 }));
    assert_eq!(row.scenarios_scored, 2);
    assert_eq!(row.score["value"], json!(-3.0));
    assert_eq!(row.vs_baseline, Some(json!([])));
    let baseline = candidate(&spec, &result(2), 0, "baseline")
        .unwrap()
        .unwrap();
    assert_eq!(
        baseline.vs_baseline, None,
        "the baseline is not compared with itself"
    );
}

/// DE-04: a top candidate's holdout re-score is stored in its `score`, beside the search's
/// own, with the flag for a constraint broken only on the holdout; without one, `null`.
#[test]
fn decision_a_top_candidates_holdout_score_is_stored() {
    use super::super::results::candidate;
    let spec = spec();
    let mut top = result(2);
    top.holdout = Some(oxy_decision::Score {
        value: Some(-9.0),
        feasible: false,
        violations: vec![oxy_decision::goal::Violation {
            constraint: "p95(lost) <= 5".into(),
            lhs: Some(7.0),
            rhs: Some(5.0),
            margin: Some(2.0),
        }],
    });
    top.holdout_infeasible = true;
    let row = candidate(&spec, &top, 1, "top").unwrap().unwrap();
    assert_eq!(row.score["value"], json!(-3.0), "the search's score stays");
    assert_eq!(row.score["feasible"], json!(true));
    assert_eq!(
        row.score["holdout"],
        json!({
            "value": -9.0, "feasible": false,
            "violations": [{ "constraint": "p95(lost) <= 5", "lhs": 7.0, "rhs": 5.0, "margin": 2.0 }],
        })
    );
    assert_eq!(row.score["holdout_infeasible"], json!(true));
    let none = candidate(&spec, &result(2), 2, "top").unwrap().unwrap();
    assert_eq!(none.score["holdout"], serde_json::Value::Null);
    assert_eq!(none.score["holdout_infeasible"], json!(false));
}

/// DE-28: a tested diff stores its Holm-adjusted p-value beside the raw one; a withheld
/// test stores neither.
#[test]
fn decision_a_tested_diffs_adjusted_p_value_is_stored() {
    use super::super::results::candidate;
    use oxy_decision::MetricDiff;
    use oxy_simulation::race::{Inference, NoInference, paired_test};
    let spec = spec();
    let Inference::Tested(t) = paired_test(&[1.0, 2.0, 4.0], 0.95) else {
        panic!("three differing pairs are tested")
    };
    let mut top = result(3);
    top.vs_baseline = vec![
        MetricDiff {
            metric: "lost".into(),
            n_pairs: 3,
            mean_diff: Some(7.0 / 3.0),
            inference: Inference::Tested(t.clone()),
            p_adjusted: Some(0.5),
        },
        MetricDiff {
            metric: "profit".into(),
            n_pairs: 3,
            mean_diff: Some(0.0),
            inference: Inference::Withheld(NoInference::IdenticalArms),
            p_adjusted: None,
        },
    ];
    let row = candidate(&spec, &top, 1, "top").unwrap().unwrap();
    let diffs = row.vs_baseline.unwrap();
    assert_eq!(
        diffs[0]["inference"]["p_value"],
        json!(t.p_value),
        "the raw one stays"
    );
    assert_eq!(diffs[0]["inference"]["p_adjusted"], json!(0.5));
    assert_eq!(
        diffs[1]["inference"],
        json!({ "withheld": "IdenticalArms" })
    );
}

/// A done run reports every batch it ran: a run that keeps detail never touches the
/// hooks (ruling R9), so the hooks' count is 0 and the plan is the count (review Important 1).
#[test]
fn decision_a_done_run_reports_every_batch() {
    use super::super::engine::batches_done;
    use oxy_decision::Partial;
    assert_eq!(
        batches_done(None, Some(4), 0),
        4,
        "evaluate with detail: the plan"
    );
    assert_eq!(batches_done(None, Some(4), 4), 4);
    assert_eq!(batches_done(None, None, 3), 3, "optimize: the hooks' count");
    let cut = Partial {
        reason: Stop::WallTime,
        batches_done: 2,
    };
    assert_eq!(
        batches_done(Some(cut), Some(4), 0),
        2,
        "partial: the engine's"
    );
}

/// A run stopped by wall time keeps the batches that finished, whether the engine stopped
/// it (the module was terminated mid-batch) or the open / loaders did on a resume.
#[test]
fn decision_a_stopped_run_keeps_its_batch_count() {
    use super::super::engine::{WALL_TIME_STOPPED, keeps_results};
    use super::super::executor::closing;
    use super::super::run::{Closing, stopped_or};
    match closing(Ending::Partial(WALL_TIME_STOPPED.into()), None, 3) {
        Closing::Partial(reason, o) => {
            assert_eq!(reason, WALL_TIME_STOPPED);
            assert_eq!(o.batches_done, 3);
            assert!(o.candidates.is_empty());
        }
        other => panic!("expected partial, got {other:?}"),
    }
    let token = tokio_util::sync::CancellationToken::new();
    let past = Instant::now();
    match stopped_or(&token, past, 2, "the module was stopped".into()) {
        Closing::Partial(reason, o) => {
            assert_eq!(
                reason, WALL_TIME_STOPPED,
                "an earlier attempt finished batches"
            );
            assert_eq!(o.batches_done, 2);
        }
        other => panic!("expected partial, got {other:?}"),
    }
    match stopped_or(&token, past, 0, "the module was stopped".into()) {
        Closing::Partial(reason, o) => {
            assert_eq!((reason.as_str(), o.batches_done), (WALL_TIME_NOTHING, 0))
        }
        other => panic!("expected partial, got {other:?}"),
    }
    // Review Minor 2: only a done or partial run stores (and can fail storing) results.
    assert!(keeps_results(&Ending::Done));
    assert!(keeps_results(&Ending::Partial(WALL_TIME.into())));
    for e in [
        Ending::Cancelled,
        Ending::Crashed,
        Ending::Failed("x".into()),
    ] {
        assert!(!keeps_results(&e), "{e:?}");
    }
}

/// A key is never dropped for its value (review Minor 4): the query excludes SQL NULL keys,
/// so a key that reads "null" is a real one.
#[test]
fn decision_entity_keys_drop_sql_null_not_the_string_null() {
    use super::super::entities::{distinct_sorted, entity_query};
    let spec = oxy_decision::spec::EntitiesSpec {
        topic: "skus".into(),
        key: "sku".into(),
        filter: Some("listed".into()),
    };
    let (request, key) = entity_query("catalog", &spec).unwrap();
    assert_eq!(key, "catalog.sku");
    let request = serde_json::to_value(&request).unwrap();
    assert_eq!(request["segments"], json!(["catalog.listed"]));
    assert_eq!(
        request["filters"],
        json!([{ "member": "catalog.sku", "operator": "set", "values": [] }])
    );
    let rows = ["B", "null", "A", "A"].map(|k| (vec![k.to_string()], 1.0));
    assert_eq!(distinct_sorted(rows.into()), ["A", "B", "null"]);
}

#[test]
fn decision_engine_errors_read_as_their_cause() {
    assert_eq!(
        EngineError::Setup("no such input".into()).to_string(),
        "no such input"
    );
    let e = EngineError::Engine(DecisionError::NoEntities);
    assert_eq!(e.to_string(), DecisionError::NoEntities.to_string());
}

#[tokio::test]
async fn a_hung_detail_write_records_a_timeout_and_the_run_finishes() {
    use super::super::detail::{DetailFilter, DetailSink, DetailStatus};
    use oxy_decision::DetailRow;
    struct Hung;
    #[async_trait::async_trait]
    impl DetailSink for Hung {
        async fn write(
            &self,
            _: uuid::Uuid,
            _: uuid::Uuid,
            _: &[DetailRow],
        ) -> Result<DetailStatus, String> {
            std::future::pending().await
        }
        async fn read(
            &self,
            _: uuid::Uuid,
            _: uuid::Uuid,
            _: DetailFilter,
        ) -> Result<Vec<DetailRow>, String> {
            Err("unused".into())
        }
    }
    let rows = vec![];
    let got = super::super::detail::write_detail(
        &Hung,
        uuid::Uuid::nil(),
        uuid::Uuid::nil(),
        Some(&rows),
        Duration::from_millis(20),
    )
    .await;
    assert!(
        got.starts_with("failed: ") && got.contains("timed out"),
        "{got}"
    );
}
