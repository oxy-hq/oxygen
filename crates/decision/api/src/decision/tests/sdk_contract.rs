//! DE-17: the TypeScript SDK's `DecisionRun` (`@oxy-hq/sdk/decision`) is written by hand
//! against what the poll route and `ctx.math.run` send, so it drifts unless something holds
//! the two together. These tests build run views through the serializers the server uses
//! and pin them to `sdk/typescript/src/decision/contract/run.<name>.json`; the SDK's
//! `index.test.ts` type-checks those same files as `DecisionRun`. A change to the shape here
//! fails this test until the fixture is rewritten (`just bless-decision-contract`), and the
//! rewritten fixture fails the SDK's test until its types follow.
//!
//! Each view exercises every branch the SDK must type: the `null`s a non-finite goal,
//! constraint side or metric leaves, the optional keys, and what a narrowed caller is
//! withheld (`run.withheld`). A new field or a new `null` belongs here too.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use oxy_decision::causal::CoefficientRange;
use oxy_decision::causal::fit::FittedEdge;
use oxy_decision::compare::{EdgeEnds, EdgeSensitivity, MetricDiff, ParameterSensitivity};
use oxy_decision::goal::{Score, Violation};
use oxy_decision::metrics::MetricSummary;
use oxy_decision::run::Override;
use oxy_decision::spec::{CausalEdgeSpec, EdgeSource, StepUnit};
use oxy_decision::{Candidate, CandidateResult, OptimizeResult, PerEntityChoice, PerEntityResult};
use oxy_decision_wire::listing::Listing;
use oxy_simulation::race::{Inference, paired_test};
use serde_json::{Value, json};

use super::super::inputs::InputNote;
use super::super::inputs::edges::{fitted_note, measured_note};
use super::super::reach::{EntityScope, scope_aggregates, scope_sensitivity};
use super::super::read::{CandidateView, Hashes, Progress, RunSummary, RunView};
use super::super::results;
use super::super::span::RunSpan;
use super::super::store::NewCandidate;

/// The SDK's copy of `name`'s view. With `OXY_BLESS=1` set, `view` is
/// written there instead of compared. `cfg(test)` though the module is test-only:
/// the env-read guard (`oxy-guards` `env_reads`) skips test code by that attribute.
#[cfg(test)]
pub(crate) fn assert_contract(name: &str, view: &RunView) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../sdk/typescript/src/decision/contract")
        .join(format!("run.{name}.json"));
    let value = serde_json::to_value(view).expect("a run view serializes");
    if std::env::var_os("OXY_BLESS").is_some() {
        let text = serde_json::to_string_pretty(&value).unwrap() + "\n";
        std::fs::write(&path, text).expect("the SDK's contract folder is writable");
        return;
    }
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
    let pinned: Value = serde_json::from_str(&text).expect("the fixture is JSON");
    assert!(
        pinned == value,
        "the `{name}` run view no longer matches the SDK's `{}`: rewrite it with \
         `just bless-decision-contract` and make `DecisionRun` (sdk/typescript/src/decision) \
         type it, so the SDK's contract test passes.\nserver sends: {}",
        path.display(),
        serde_json::to_string_pretty(&value).unwrap(),
    );
}

/// A run summary as `read::summary` fills it, with `input_notes`, `apps` and `span` given.
pub(crate) fn summary(mode: &str, input_notes: Option<Value>, span: Option<RunSpan>) -> RunSummary {
    let apps = vec![Listing {
        app: "replenish".into(),
        levers: vec!["ship_qty".into()],
    }];
    RunSummary {
        run_id: uuid::Uuid::from_u128(0x0193_f6a0_0000_7000_8000_0000_0000_0001),
        decision: "restock".into(),
        app: Some("replenish".into()),
        apps: serde_json::to_value(apps).unwrap(),
        environment: Some("production".into()),
        mode: mode.into(),
        status: "done".into(),
        progress: Progress {
            batches_done: 4,
            batches_planned: Some(4),
        },
        hashes: Hashes {
            spec: Some("a1".into()),
            control_schema_revision: None,
            module: Some("b2".into()),
            initial_state: Some("c3".into()),
            current_parameters: Some("d4".into()),
        },
        seed: Some(u64::MAX.to_string()),
        partial_reason: None,
        detail_status: Some("written 120".into()),
        error: None,
        budgets: json!({ "max_cells": 1_000_000 }),
        inputs_as_of: json!({ "demand": "2026-12-01T00:00:00+00:00" }),
        input_notes,
        span,
        queued_at: "2026-12-01T00:00:00+00:00".into(),
        started_at: Some("2026-12-01T00:00:01+00:00".into()),
        finished_at: Some("2026-12-01T00:01:00+00:00".into()),
    }
}

fn candidate(ship_qty: f64) -> Candidate {
    Candidate::from([
        ("ship_qty".to_string(), ship_qty),
        ("express".to_string(), 1.0),
        ("mode".to_string(), 1.0),
    ])
}

/// A metric whose mean overflowed and one quantile with it, beside a finite one.
fn metrics(mean: Option<f64>) -> BTreeMap<String, MetricSummary> {
    BTreeMap::from([(
        "lost".to_string(),
        MetricSummary {
            mean,
            quantiles: BTreeMap::from([("p5".into(), None), ("p50".into(), Some(10.0))]),
        },
    )])
}

fn tested_diff(p_adjusted: Option<f64>) -> MetricDiff {
    let inference = paired_test(&[1.0, 2.0, 4.0], 0.95);
    assert!(matches!(inference, Inference::Tested(_)));
    MetricDiff {
        metric: "lost".into(),
        n_pairs: 3,
        mean_diff: Some(2.0),
        inference,
        p_adjusted,
    }
}

/// A goal that could not be computed and a constraint whose left side could not either.
fn unevaluable() -> Score {
    Score {
        value: None,
        feasible: false,
        violations: vec![Violation {
            constraint: "p95(lost) <= 1".into(),
            lhs: None,
            rhs: Some(1.0),
            margin: None,
        }],
    }
}

fn optimize_result() -> OptimizeResult {
    let baseline = CandidateResult {
        candidate: candidate(0.0),
        score: unevaluable(),
        metrics: metrics(None),
        vs_baseline: vec![],
        scenarios_scored: 64,
        holdout: Some(Score {
            value: Some(-1.5),
            feasible: false,
            violations: vec![Violation {
                constraint: "p95(lost) <= 1".into(),
                lhs: Some(2.0),
                rhs: Some(1.0),
                margin: Some(1.0),
            }],
        }),
        holdout_infeasible: false,
    };
    let top = CandidateResult {
        candidate: candidate(150.0),
        score: Score {
            value: Some(-1.0),
            feasible: true,
            violations: vec![],
        },
        metrics: metrics(Some(12.0)),
        vs_baseline: vec![tested_diff(Some(0.04))],
        scenarios_scored: 64,
        holdout: None,
        holdout_infeasible: false,
    };
    let infeasible = CandidateResult {
        candidate: candidate(300.0),
        score: unevaluable(),
        metrics: metrics(Some(30.0)),
        vs_baseline: vec![MetricDiff {
            metric: "lost".into(),
            n_pairs: 0,
            mean_diff: None,
            inference: paired_test(&[], 0.95),
            p_adjusted: None,
        }],
        scenarios_scored: 16,
        holdout: None,
        holdout_infeasible: false,
    };
    OptimizeResult {
        baseline,
        top: vec![top],
        infeasible: vec![infeasible],
        parameters: vec![ParameterSensitivity {
            parameter: "ship_qty".into(),
            points: vec![(0.0, -2.0), (150.0, -1.0)],
            spread: Some(1.0),
        }],
        edges: vec![EdgeSensitivity {
            edge: "price".into(),
            best: EdgeEnds {
                at_low: Some(-1.2),
                at_high: None,
            },
            baseline: EdgeEnds {
                at_low: Some(-2.2),
                at_high: Some(-1.8),
            },
        }],
        edges_used: vec![
            ("price".into(), EdgeSource::Assumed),
            ("lift".into(), EdgeSource::Fitted),
            ("promo".into(), EdgeSource::Measured),
        ],
        overridden: vec![Override {
            entity: "SKU-1".into(),
            parameter: "ship_qty".into(),
            value: 90.0,
        }],
        detail: None,
        partial: None,
        causal_floor_hits: BTreeMap::from([("price".into(), 3)]),
        per_entity: Some(PerEntityResult {
            rows: vec![
                PerEntityChoice {
                    entity: "SKU-1".into(),
                    parameter: "ship_qty".into(),
                    live: 0.0,
                    suggested: 150.0,
                },
                // An index the lever's values do not hold decodes to `null`.
                PerEntityChoice {
                    entity: "SKU-2".into(),
                    parameter: "mode".into(),
                    live: 5.0,
                    suggested: 1.0,
                },
            ],
            score: unevaluable(),
            metrics: metrics(None),
            // The ascent's prediction met the constraint the simulation breaks (DE-19); no
            // gap without both values.
            predicted: Score {
                value: Some(12.5),
                feasible: true,
                violations: vec![],
            },
            additivity_gap: None,
            vs_baseline: vec![tested_diff(None)],
            passes: 2,
            converged: true,
        }),
    }
}

fn edge(lookback: Option<usize>, fit_only_when: Option<&str>) -> CausalEdgeSpec {
    CausalEdgeSpec {
        driver: Some("inputs.price".into()),
        action: None,
        affects: "demand".into(),
        form: None,
        shape: None,
        lag: 0,
        carryover: None,
        at: None,
        source: EdgeSource::Fitted,
        coefficient: None,
        measure: Some("sales.units".into()),
        driver_measure: Some("sales.price".into()),
        time_dimension: Some("day".into()),
        lookback,
        fit_only_when: fit_only_when.map(String::from),
        across: None,
    }
}

/// Where each `fitted` / `measured` edge's coefficient came from, as `inputs::edges` notes it.
fn fits() -> BTreeMap<String, Value> {
    let fitted = FittedEdge {
        coefficient: 0.2,
        std_error: 0.05,
        t: 4.0,
        observations: 900,
        entities: 2,
        range: CoefficientRange {
            low: 0.1,
            likely: 0.2,
            high: 0.3,
        },
    };
    let experiment = "experiment:promo-lift".to_string();
    BTreeMap::from([
        (
            "lift".into(),
            fitted_note(&fitted, &edge(None, None), StepUnit::Day),
        ),
        (
            "promo".into(),
            measured_note(0.3, &[&experiment], Some(0.03)),
        ),
    ])
}

fn input_notes() -> Value {
    let projection = InputNote {
        source: "projection".into(),
        group: Some("day".into()),
        independent: false,
        fitted_without_censoring: true,
        declared_spread: false,
        negative_draws: None,
        negative_draws_partial: true,
        history_steps: Some(90),
        observable_steps: Some(84),
        regressors: BTreeMap::from([("promo".into(), 0.12)]),
    };
    let forecast = InputNote {
        source: "forecast".into(),
        independent: true,
        declared_spread: true,
        negative_draws: Some(4),
        ..InputNote::default()
    };
    serde_json::to_value(BTreeMap::from([
        ("demand".to_string(), projection),
        ("lead_days".to_string(), forecast),
    ]))
    .unwrap()
}

/// A stored candidate as the poll view reads its row back (`read::view`).
fn shown(c: NewCandidate) -> CandidateView {
    CandidateView {
        ordinal: Some(c.ordinal),
        role: Some(c.role),
        parameters: c.parameters,
        scenarios_scored: Some(c.scenarios_scored),
        score: c.score,
        metrics: c.metrics,
        vs_baseline: c.vs_baseline,
    }
}

/// A finished `optimize` run as `ctx.math.run` reads it: unscoped, nothing withheld.
fn optimize_view() -> RunView {
    let spec = super::spec();
    let result = optimize_result();
    let candidates = results::optimized(&spec, &result).expect("the candidates decode");
    let mut sensitivity = results::sensitivity(&spec, &result);
    results::annotate_edges(&mut sensitivity, &fits());
    let span = RunSpan {
        entities: Some(2),
        entity_key: "sku".into(),
        periods: 12,
        step: "day",
    };
    RunView {
        run: summary("optimize", Some(input_notes()), Some(span)),
        candidates: candidates.into_iter().map(shown).collect(),
        sensitivity: Some(sensitivity),
        backtest: None,
        reach: None,
    }
}

#[test]
fn decision_sdk_contract_an_optimize_run_matches_the_sdk_fixture() {
    let view = optimize_view();
    let text = serde_json::to_string(&view).unwrap();
    assert!(
        text.contains(r#""lhs":null"#),
        "the fixture carries a null side: {text}"
    );
    assert!(
        text.contains(r#""live":null"#),
        "and an undecodable per-entity value"
    );
    assert_contract("optimize", &view);
}

/// The same run polled by a caller narrowed away from one of its entities: the aggregates
/// withheld (ruling R35), the ranking hidden (B15), the span's count dropped.
#[test]
fn decision_sdk_contract_a_withheld_run_matches_the_sdk_fixture() {
    let mut view = optimize_view();
    let scope = EntityScope::Within(BTreeSet::from(["SKU-1".to_string()]));
    scope_aggregates(&mut view, &scope, &["SKU-1".into(), "SKU-2".into()]);
    scope_sensitivity(&mut view.sensitivity, &scope);
    assert!(view.reach.is_some(), "the aggregates are withheld");
    assert_contract("withheld", &view);
}
