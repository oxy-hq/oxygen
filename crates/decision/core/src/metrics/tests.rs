use super::*;
use crate::DecisionError;
use crate::spec;

fn spec_with(metrics: &str) -> DecisionSpec {
    spec::parse(&format!(
        r#"
name: unit
module: functions/unit.decision.ts
entities: {{ topic: t, key: k }}
horizon: {{ step: day, length: 2 }}
scenarios: 1
seed: 1
inputs: {{ d: {{ source: custom }} }}
state: {{ level: int, pipe: delay }}
policies: [{{ export: p }}]
parameters: {{ knob: {{ type: number, min: 0, max: 9, default: 1 }} }}
outputs: [x]
business_logic: ["x = d"]
metrics: {metrics}
goal: {{ maximize: "p50(m)" }}
"#
    ))
    .unwrap()
}

fn frame(rows: usize, cols: &[(&str, Vec<f64>)]) -> Frame {
    let mut f = Frame::new(rows);
    for (n, c) in cols {
        f.insert(n, c.clone()).unwrap();
    }
    f
}

fn fields() -> BTreeSet<String> {
    BTreeSet::from(["ship".to_string()])
}

#[test]
fn type_7_quantiles() {
    let v = [1.0, 2.0, 3.0, 4.0];
    assert_eq!(quantile(&v, 0.5), Some(2.5));
    assert_eq!(quantile(&v, 0.0), Some(1.0));
    assert_eq!(quantile(&v, 1.0), Some(4.0));
    assert_eq!(quantile(&v, 0.25), Some(1.75));
    assert_eq!(quantile(&[], 0.5), None);
    assert_eq!(quantile(&[7.0], 0.95), Some(7.0));
}

#[test]
fn an_unknown_name_in_a_metric_is_refused_at_compile() {
    let spec = spec_with(r#"{ m: { sum: "unmett" }, k: { count_steps: "nope > 0" } }"#);
    let err = CompiledMetrics::compile(&spec, &fields()).unwrap_err();
    assert_eq!(err.problems.len(), 2, "{err:?}");
    assert!(err.problems.iter().any(|p| p.contains("unmett")));
    assert!(err.problems.iter().any(|p| p.contains("nope")));
}

#[test]
fn every_scope_resolves() {
    let spec = spec_with(
        r#"{ m: { sum: "x + state.level + pipe + d + knob + action.ship + ship + outputs.x + inputs.d + parameters.knob + causal.c" } }"#,
    );
    CompiledMetrics::compile_with(&spec, &fields(), &["a".into()]).unwrap_err();
    let spec = spec_with(
        r#"{ m: { sum: "x + state.level + pipe + d + knob + action.ship + ship + outputs.x + inputs.d + parameters.knob + a + attributes.a" } }"#,
    );
    CompiledMetrics::compile_with(&spec, &fields(), &["a".into()]).unwrap();
}

/// Two entities in one scenario (id 7) for one candidate.
fn step<'a>(f: &'a [Frame; 7], shape: BatchShape, scenarios: &'a [u32]) -> MetricStep<'a> {
    MetricStep {
        t: 0,
        shape,
        scenarios,
        outputs: &f[0],
        state: &f[1],
        actions: &f[2],
        inputs: &f[3],
        attributes: &f[4],
        parameters: &f[5],
        causal: &f[6],
    }
}

fn folded(m: &CompiledMetrics, buf: &MetricBuffer, ids: &[u32], c: usize) -> ScenarioTotals {
    let mut totals = ScenarioTotals::keyed(c, ids);
    m.fold_into(buf, ids, &mut totals);
    totals
}

/// The map walk `accumulate` replaced: per row, per metric, straight into the map.
fn map_totals(
    m: &CompiledMetrics,
    steps: &[[Frame; 7]],
    shape: BatchShape,
    ids: &[u32],
) -> ScenarioTotals {
    let mut totals = ScenarioTotals::keyed(shape.candidates, ids);
    for f in steps {
        let st = step(f, shape, ids);
        let rows = shape.rows();
        let zeros = vec![0.0; rows];
        let cols: Vec<&[f64]> = (m.sources.iter())
            .map(|(sc, n)| st.frame(*sc).get(n).unwrap_or(&zeros))
            .collect();
        for (name, kind, expr) in &m.metrics {
            for (row, &v) in expr.eval_columns(&cols, rows).iter().enumerate() {
                let add = match kind {
                    Kind::Sum => v,
                    Kind::CountSteps => f64::from(u8::from(v != 0.0)),
                };
                let (c, s, _) = shape.parts(row);
                *(totals.0.get_mut(&c).unwrap().get_mut(&ids[s]).unwrap())
                    .entry(name.clone())
                    .or_insert(0.0) += add;
            }
        }
    }
    totals
}

#[test]
fn dense_totals_match_map_totals() {
    let spec = spec_with(
        r#"{ m: { sum: "x * 0.1 + d / 3" }, c: { count_steps: "x > 4" }, k: { sum: "x * knob" } }"#,
    );
    let metrics = CompiledMetrics::compile(&spec, &fields()).unwrap();
    let shape = BatchShape {
        candidates: 3,
        scenarios: 2,
        entities: 3,
    };
    let rows = shape.rows();
    let mut seed = 12345u64;
    let mut next = move || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as f64 / (1u64 << 31) as f64 * 10.0
    };
    let steps: Vec<[Frame; 7]> = (0..40)
        .map(|_| {
            let mut col = || (0..rows).map(|_| next()).collect::<Vec<_>>();
            [
                frame(rows, &[("x", col())]),
                frame(
                    rows,
                    &[("level", vec![0.0; rows]), ("pipe", vec![0.0; rows])],
                ),
                frame(rows, &[("ship", vec![0.0; rows])]),
                frame(rows, &[("d", col())]),
                Frame::new(rows),
                frame(rows, &[("knob", col())]),
                Frame::new(rows),
            ]
        })
        .collect();
    let ids = [4, 11];
    let mut buf = metrics.buffer(shape);
    for f in &steps {
        metrics.accumulate(&step(f, shape, &ids), &mut buf).unwrap();
    }
    let dense = folded(&metrics, &buf, &ids, 3);
    let expected = map_totals(&metrics, &steps, shape, &ids);
    assert_eq!(dense, expected);
    for (c, per) in &expected.0 {
        for (s, ms) in per {
            for (n, v) in ms {
                assert_eq!(dense.0[c][s][n].to_bits(), v.to_bits());
            }
        }
    }
}

#[test]
fn totals_sum_over_entities() {
    let spec = spec_with(r#"{ m: { sum: "x" }, c: { count_steps: "x > 1" } }"#);
    let metrics = CompiledMetrics::compile(&spec, &fields()).unwrap();
    let shape = BatchShape {
        candidates: 1,
        scenarios: 1,
        entities: 2,
    };
    let frames = [
        frame(2, &[("x", vec![3.0, 3.0])]),
        frame(2, &[("level", vec![0.0; 2]), ("pipe", vec![0.0; 2])]),
        frame(2, &[("ship", vec![0.0; 2])]),
        frame(2, &[("d", vec![0.0; 2])]),
        Frame::new(2),
        frame(2, &[("knob", vec![1.0; 2])]),
        Frame::new(2),
    ];
    let mut buf = metrics.buffer(shape);
    for _ in 0..2 {
        metrics
            .accumulate(&step(&frames, shape, &[7]), &mut buf)
            .unwrap();
    }
    let totals = folded(&metrics, &buf, &[7], 1);
    let got = &totals.0[&0][&7];
    assert_eq!(got["m"], 12.0);
    assert_eq!(got["c"], 4.0);
}

#[test]
fn totals_are_keyed_by_candidate_and_scenario_id() {
    let spec = spec_with(r#"{ m: { sum: "x" } }"#);
    let metrics = CompiledMetrics::compile(&spec, &fields()).unwrap();
    let shape = BatchShape {
        candidates: 2,
        scenarios: 2,
        entities: 1,
    };
    let frames = [
        frame(4, &[("x", vec![1.0, 2.0, 10.0, 20.0])]),
        frame(4, &[("level", vec![0.0; 4]), ("pipe", vec![0.0; 4])]),
        frame(4, &[("ship", vec![0.0; 4])]),
        frame(4, &[("d", vec![0.0; 4])]),
        Frame::new(4),
        frame(4, &[("knob", vec![1.0; 4])]),
        Frame::new(4),
    ];
    let mut buf = metrics.buffer(shape);
    metrics
        .accumulate(&step(&frames, shape, &[5, 9]), &mut buf)
        .unwrap();
    let totals = folded(&metrics, &buf, &[5, 9], 2);
    assert_eq!(totals.0[&0][&5]["m"], 1.0);
    assert_eq!(totals.0[&0][&9]["m"], 2.0);
    assert_eq!(totals.0[&1][&5]["m"], 10.0);
    assert_eq!(totals.0[&1][&9]["m"], 20.0);
}

#[test]
fn a_non_finite_metric_value_is_reported_with_its_row() {
    let spec = spec_with(r#"{ m: { sum: "x / 0" } }"#);
    let metrics = CompiledMetrics::compile(&spec, &fields()).unwrap();
    let shape = BatchShape {
        candidates: 1,
        scenarios: 1,
        entities: 1,
    };
    let frames = [
        frame(1, &[("x", vec![1.0])]),
        frame(1, &[("level", vec![0.0]), ("pipe", vec![0.0])]),
        frame(1, &[("ship", vec![0.0])]),
        frame(1, &[("d", vec![0.0])]),
        Frame::new(1),
        frame(1, &[("knob", vec![1.0])]),
        Frame::new(1),
    ];
    let mut buf = metrics.buffer(shape);
    let err = metrics
        .accumulate(&step(&frames, shape, &[0]), &mut buf)
        .unwrap_err();
    assert_eq!(
        err,
        MetricError::NonFinite(NonFiniteMetric {
            metric: "m".into(),
            row: 0
        })
    );
}

#[test]
fn a_metric_reading_an_action_no_policy_set_is_an_error_not_zero() {
    let spec = spec_with(r#"{ m: { sum: "x + action.ship" } }"#);
    let metrics = CompiledMetrics::compile(&spec, &fields()).unwrap();
    let shape = BatchShape {
        candidates: 1,
        scenarios: 1,
        entities: 1,
    };
    let frames = [
        frame(1, &[("x", vec![1.0])]),
        frame(1, &[("level", vec![0.0]), ("pipe", vec![0.0])]),
        Frame::new(1),
        frame(1, &[("d", vec![0.0])]),
        Frame::new(1),
        frame(1, &[("knob", vec![1.0])]),
        Frame::new(1),
    ];
    let mut buf = metrics.buffer(shape);
    let err = metrics
        .accumulate(&step(&frames, shape, &[0]), &mut buf)
        .unwrap_err();
    assert_eq!(
        err,
        MetricError::MissingAction {
            metric: "m".into(),
            action: "ship".into()
        }
    );
    let totals = folded(&metrics, &buf, &[0], 1);
    assert!(totals.0[&0][&0].is_empty(), "nothing accumulated");
}

#[test]
fn summaries_have_mean_and_keyed_quantiles() {
    let per: BTreeMap<u32, BTreeMap<String, f64>> = (0..5u32)
        .map(|s| (s, BTreeMap::from([("m".to_string(), f64::from(s) * 10.0)])))
        .collect();
    let s = summarize(&per, &[0.05, 0.5, 0.95]).unwrap();
    let m = &s["m"];
    assert_eq!(m.mean, Some(20.0));
    assert_eq!(m.quantiles["p5"], Some(2.0));
    assert_eq!(m.quantiles["p50"], Some(20.0));
    assert_eq!(m.quantiles["p95"], Some(38.0));
    // one scenario: every quantile is that value
    let one = BTreeMap::from([(0u32, BTreeMap::from([("m".to_string(), 3.0)]))]);
    let s = summarize(&one, &[0.05, 0.95]).unwrap();
    assert_eq!(s["m"].quantiles["p5"], Some(3.0));
    assert_eq!(s["m"].mean, Some(3.0));
    assert!(summarize(&BTreeMap::new(), &[0.5]).unwrap().is_empty());
}

#[test]
fn totals_near_max_refuse_mean_before_overflow() {
    let t: BTreeMap<u32, BTreeMap<String, f64>> = (0..2u32)
        .map(|s| (s, BTreeMap::from([("m".to_string(), 1.5e308)])))
        .collect();
    assert!(matches!(
        summarize(&t, &[0.5]),
        Err(DecisionError::NonFiniteSummary { what: "mean", .. })
    ));
}

#[test]
fn a_quantile_that_overflows_is_refused() {
    // Interpolating between -1.7e308 and 1.7e308 overflows the span.
    let t: BTreeMap<u32, BTreeMap<String, f64>> = [-1.7e308, 1.7e308]
        .into_iter()
        .enumerate()
        .map(|(s, v)| (s as u32, BTreeMap::from([("m".to_string(), v)])))
        .collect();
    assert!(matches!(
        summarize(&t, &[0.5]),
        Err(DecisionError::NonFiniteSummary {
            what: "quantile",
            ..
        })
    ));
}
