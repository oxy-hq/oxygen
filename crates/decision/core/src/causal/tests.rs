use super::*;
use crate::spec;

fn spec_with(causal: &str) -> spec::DecisionSpec {
    spec_parse(causal, "").unwrap()
}

/// The test spec with these edges, `extra` appended to the `spend` parameter's flow map.
fn spec_parse(causal: &str, extra: &str) -> Result<spec::DecisionSpec, spec::SpecError> {
    let yaml = format!(
        r#"
name: t
module: functions/t.decision.ts
entities: {{ topic: sales, key: sku }}
horizon: {{ step: day, length: 30 }}
scenarios: 10
seed: 1
inputs:
  demand: {{ source: projection, measure: sales.units }}
state: {{ stock: int }}
policies: [{{ export: policy }}]
parameters:
  spend: {{ type: number, min: 0, max: 500, step: 50, default: 100{extra} }}
causal:
{causal}
outputs: [unmet]
metrics: {{ revenue: {{ sum: "unmet * price" }} }}
goal: {{ maximize: "p50(revenue)" }}
"#
    );
    spec::parse(&yaml)
}

fn graph_from(
    causal: &str,
    external: &[(&str, CoefficientRange)],
) -> Result<CausalGraph, DecisionError> {
    let spec = spec_with(causal);
    let ext = external.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    CausalGraph::compile(&spec, &ext, &BTreeMap::new())
}

fn coef_frame(rows: usize, name: &str, c: f64) -> Frame {
    let mut f = Frame::new(rows);
    f.insert(name, vec![c; rows]).unwrap();
    f
}

fn input_frame(rows: usize, v: f64) -> Frame {
    let mut f = Frame::new(rows);
    f.insert("demand", vec![v; rows]).unwrap();
    f
}

#[test]
fn triangular_sampling_hits_the_ends_and_mode() {
    let r = CoefficientRange {
        low: 0.3,
        likely: 0.6,
        high: 0.8,
    };
    assert_eq!(r.sample(0.0), 0.3);
    assert!((r.sample(1.0 - 1e-12) - 0.8).abs() < 1e-5);
    assert!((r.sample((0.6 - 0.3) / (0.8 - 0.3)) - 0.6).abs() < 1e-12);
    assert_eq!(CoefficientRange::fixed(2.0).sample(0.7), 2.0);
}

const RETURNING: &str = r#"
  returning:
    driver: outputs.unmet
    affects: demand
    lag: 1
    source: assumed
    coefficient: { low: 0.5, likely: 0.625, high: 0.75 }"#;

#[test]
fn coefficients_are_shared_across_candidates_and_differ_across_scenarios() {
    let g = graph_from(RETURNING, &[]).unwrap();
    let a = g.sample(42, &[0, 1, 2]);
    assert_eq!(a, g.sample(42, &[0, 1, 2]));
    let v = &a["returning"];
    assert_eq!(v.len(), 3);
    assert!(v[0] != v[1] || v[1] != v[2]);
    // a scenario's coefficient does not depend on which slice it is in
    assert_eq!(g.sample(42, &[2])["returning"][0], v[2]);
}

#[test]
fn returning_buyers_add_to_tomorrow() {
    let g = graph_from(
        "  returning:\n    driver: outputs.unmet\n    affects: demand\n    lag: 1\n    source: assumed\n    coefficient: 0.625",
        &[],
    )
    .unwrap();
    let coef = coef_frame(1, "returning", 0.625);
    let past = |_: &str, k: usize| Cow::from(vec![if k == 1 { 8.0 } else { 0.0 }]);
    let mut inputs = input_frame(1, 10.0);
    g.apply(3, &mut inputs, &coef, &past, &mut g.carryover(1));
    assert_eq!(inputs.get("demand").unwrap(), &[15.0]);
}

#[test]
fn ad_uplift_diminishes_and_lags() {
    let g = graph_from(
        "  ad:\n    action: spend\n    affects: demand\n    shape: diminishing\n    lag: 3\n    form: multiply\n    at: 100\n    source: assumed\n    coefficient: 0.25",
        &[],
    )
    .unwrap();
    let coef = coef_frame(1, "ad", 0.25);
    let past = |_: &str, _: usize| Cow::from(vec![100.0]);
    let mut carry = g.carryover(1);
    for t in 0..3 {
        let mut inputs = input_frame(1, 10.0);
        g.apply(t, &mut inputs, &coef, &past, &mut carry);
        assert_eq!(inputs.get("demand").unwrap(), &[10.0], "t={t}");
    }
    for t in 3..6 {
        let mut inputs = input_frame(1, 10.0);
        g.apply(t, &mut inputs, &coef, &past, &mut carry);
        assert!(
            (inputs.get("demand").unwrap()[0] - 12.5).abs() < 1e-12,
            "t={t}"
        );
    }
}

const CARRY: &str = "  ad:\n    action: spend\n    affects: demand\n    carryover: 14\n    at: 1\n    source: assumed\n    coefficient: 1.0";

/// The adjusted input's adstock (demand 1 × (1 + 1 × a / 1) − 1) at each step `0..=last`,
/// stepping the graph in order as the step loop does.
fn adstocks_via_apply(g: &CausalGraph, last: usize, x: &dyn Fn(usize) -> f64) -> Vec<f64> {
    let coef = coef_frame(1, "ad", 1.0);
    let mut carry = g.carryover(1);
    (0..=last)
        .map(|t| {
            // past(name, k) = the action's value k steps before t
            let past = |_: &str, k: usize| Cow::from(vec![if k <= t { x(t - k) } else { 0.0 }]);
            let mut inputs = input_frame(1, 1.0);
            g.apply(t, &mut inputs, &coef, &past, &mut carry);
            inputs.get("demand").unwrap()[0] - 1.0
        })
        .collect()
}

fn adstock_via_apply(g: &CausalGraph, t: usize, x: &dyn Fn(usize) -> f64) -> f64 {
    adstocks_via_apply(g, t, x)[t]
}

const CARRY_N7_LAG2: &str = "  ad:\n    action: spend\n    affects: demand\n    carryover: 7\n    lag: 2\n    at: 1\n    source: assumed\n    coefficient: 1.0";

#[test]
fn recursive_adstock_matches_exact_sum() {
    let g = graph_from(CARRY_N7_LAG2, &[]).unwrap();
    let (n, lag, steps) = (7, 2usize, 400usize);
    let mut seed = 99u64;
    let actions: Vec<f64> = (0..steps)
        .map(|_| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as f64 / (1u64 << 31) as f64 * 500.0
        })
        .collect();
    let got = adstocks_via_apply(&g, steps - 1, &|s| actions[s]);
    let r = 0.05f64.powf(1.0 / n as f64);
    for t in lag..steps {
        // phase 1's exact sum over every past step
        let (mut exact, mut w) = (0.0, 1.0 - r);
        for j in 0..=(t - lag) {
            exact += w * actions[t - lag - j];
            w *= r;
        }
        assert!(
            ((got[t] - exact) / exact).abs() < 1e-12,
            "t={t}: {} vs {exact}",
            got[t]
        );
    }
}

#[test]
fn carryover_keeps_a_sustained_level_and_fades_a_pulse() {
    let g = graph_from(CARRY, &[]).unwrap();
    let r = 0.05f64.powf(1.0 / 14.0);
    let sustained = |_: usize| 100.0;
    assert!((adstock_via_apply(&g, 0, &sustained) - (1.0 - r) * 100.0).abs() < 1e-9);
    assert!((adstock_via_apply(&g, 20 * 14, &sustained) - 100.0).abs() < 1e-6);
    let pulse = |s: usize| if s == 0 { 100.0 } else { 0.0 };
    let w0 = adstock_via_apply(&g, 0, &pulse);
    let w14 = adstock_via_apply(&g, 14, &pulse);
    assert!((w14 / w0 - 0.05).abs() < 1e-12, "{}", w14 / w0);
}

#[test]
fn edges_apply_in_declaration_order_on_the_adjusted_input() {
    let g = graph_from(
        "  first:\n    driver: outputs.unmet\n    affects: demand\n    lag: 1\n    source: assumed\n    coefficient: 1.0\n  second:\n    action: spend\n    affects: demand\n    at: 1\n    lag: 0\n    source: assumed\n    coefficient: 1.0",
        &[],
    )
    .unwrap();
    let mut coef = coef_frame(1, "first", 1.0);
    coef.insert("second", vec![1.0]).unwrap();
    let past = |_: &str, k: usize| Cow::from(vec![if k == 1 { 5.0 } else { 1.0 }]);
    let mut inputs = input_frame(1, 10.0);
    g.apply(1, &mut inputs, &coef, &past, &mut g.carryover(1));
    // (10 + 5) * (1 + 1 * 1) = 30; reversed order would give 10 * 2 + 5 = 25
    assert_eq!(inputs.get("demand").unwrap(), &[30.0]);
}

#[test]
fn an_unresolved_fitted_edge_is_refused() {
    let fitted = "  price_effect:\n    action: spend\n    affects: demand\n    source: fitted\n    measure: sales.units\n    driver_measure: sales.price\n    time_dimension: day";
    match graph_from(fitted, &[]) {
        Err(DecisionError::UnresolvedEdge(n)) => assert_eq!(n, "price_effect"),
        other => panic!("{:?}", other.err()),
    }
    let g = graph_from(fitted, &[("price_effect", CoefficientRange::fixed(0.1))]).unwrap();
    assert_eq!(
        g.edge_range("price_effect"),
        Some(CoefficientRange::fixed(0.1))
    );
}

#[test]
fn a_pinned_edge_overrides_its_range_and_edges_are_listed() {
    let yaml_graph = graph_from(RETURNING, &[]).unwrap();
    assert_eq!(
        yaml_graph.edge_source("returning"),
        Some(EdgeSource::Assumed)
    );
    assert_eq!(yaml_graph.edge_names().collect::<Vec<_>>(), ["returning"]);
    assert_eq!(yaml_graph.edge_range("returning").unwrap().low, 0.5);
    let pinned = BTreeMap::from([("returning".to_string(), 0.9)]);
    let spec = spec_with(RETURNING);
    let g = CausalGraph::compile(&spec, &BTreeMap::new(), &pinned).unwrap();
    assert_eq!(
        g.edge_range("returning"),
        Some(CoefficientRange::fixed(0.9))
    );
    assert_eq!(g.sample(1, &[0, 1])["returning"], vec![0.9, 0.9]);
}

const LOST: &str = "  lost:\n    driver: outputs.unmet\n    affects: demand\n    lag: 1\n    form: multiply\n    source: assumed\n    coefficient: -0.5";

/// Ruling R28 (c): a multiply factor `1 + c · x` below 0 is floored at 0, so the input
/// stays ≥ 0, and each floored row is counted per edge.
#[test]
fn a_linear_multiply_driver_edge_floors_at_zero_and_counts() {
    let g = graph_from(LOST, &[]).unwrap();
    let coef = coef_frame(3, "lost", -0.5);
    // Rows: driver 10 → 1 − 5 < 0 (floored), 1 → 0.5, 2 → exactly 0 (not floored).
    let past = |_: &str, _: usize| Cow::from(vec![10.0, 1.0, 2.0]);
    let mut carry = g.carryover(3);
    for t in 1..3 {
        let mut inputs = input_frame(3, 10.0);
        g.apply(t, &mut inputs, &coef, &past, &mut carry);
        assert_eq!(inputs.get("demand").unwrap(), &[0.0, 5.0, 0.0], "t={t}");
    }
    let hits: Vec<(&str, Vec<u64>)> = (g.floored(&carry))
        .map(|(name, rows)| (name, rows.to_vec()))
        .collect();
    assert_eq!(hits, [("lost", vec![2, 0, 0])]);
}

/// Radish's edge: `wait = 100` minutes at `c = −0.3` gives `1 − 0.3 · ln(11)/ln 2 ≈ −0.038`.
#[test]
fn a_diminishing_driver_edge_floors_at_zero() {
    let g = graph_from(
        "  long_wait_lost:\n    driver: outputs.unmet\n    affects: demand\n    lag: 1\n    form: multiply\n    shape: diminishing\n    at: 10\n    source: assumed\n    coefficient: -0.3",
        &[],
    )
    .unwrap();
    let coef = coef_frame(2, "long_wait_lost", -0.3);
    let past = |_: &str, _: usize| Cow::from(vec![100.0, 10.0]);
    let mut carry = g.carryover(2);
    let mut inputs = input_frame(2, 40.0);
    g.apply(1, &mut inputs, &coef, &past, &mut carry);
    let demand = inputs.get("demand").unwrap();
    assert_eq!(demand[0], 0.0);
    assert!((demand[1] - 28.0).abs() < 1e-12, "{demand:?}");
    let hits: Vec<(&str, Vec<u64>)> = (g.floored(&carry))
        .map(|(name, rows)| (name, rows.to_vec()))
        .collect();
    assert_eq!(hits, [("long_wait_lost", vec![1, 0])]);
}

/// Ruling R29: the floor clamps only a real negative factor. A diminishing shape below
/// `x/at = −1` is NaN (`ln` of a negative); it reaches the input, where the step loop
/// refuses it as non-finite, and is never counted as floored.
#[test]
fn a_nan_factor_is_not_floored() {
    let g = graph_from(
        "  lost:\n    driver: outputs.unmet\n    affects: demand\n    lag: 1\n    form: multiply\n    shape: diminishing\n    at: 10\n    source: assumed\n    coefficient: -0.3",
        &[],
    )
    .unwrap();
    let coef = coef_frame(1, "lost", -0.3);
    let past = |_: &str, _: usize| Cow::from(vec![-20.0]);
    let mut carry = g.carryover(1);
    let mut inputs = input_frame(1, 40.0);
    g.apply(1, &mut inputs, &coef, &past, &mut carry);
    assert!(inputs.get("demand").unwrap()[0].is_nan());
    let hits: Vec<(&str, Vec<u64>)> = (g.floored(&carry))
        .map(|(name, rows)| (name, rows.to_vec()))
        .collect();
    assert_eq!(hits, [("lost", vec![0])]);
}

const SATURATING: &str = "  ad:\n    action: spend\n    affects: demand\n    shape: saturating\n    form: multiply\n    at: 100\n    source: assumed\n    coefficient: 0.25";

/// The demand a `saturating` ad edge leaves on a base of 10 at each spend.
fn saturating_demand(spend: f64, c: f64) -> f64 {
    let g = graph_from(SATURATING, &[]).unwrap();
    let coef = coef_frame(1, "ad", c);
    let past = move |_: &str, _: usize| Cow::from(vec![spend]);
    let mut inputs = input_frame(1, 10.0);
    g.apply(0, &mut inputs, &coef, &past, &mut g.carryover(1));
    inputs.get("demand").unwrap()[0]
}

/// `c` reads as the uplift at `at`, as for the other shapes, and `2c` is the ceiling.
#[test]
fn a_saturating_edge_matches_the_others_at_at_and_levels_off() {
    assert!((saturating_demand(100.0, 0.25) - 12.5).abs() < 1e-12);
    assert!((saturating_demand(300.0, 0.25) - 10.0 * (1.0 + 0.25 * 1.5)).abs() < 1e-12);
    let far = saturating_demand(1e9, 0.25);
    assert!(far < 15.0 && far > 14.999, "ceiling 1 + 2c: {far}");
    assert_eq!(saturating_demand(0.0, 0.25), 10.0);
}

/// Each extra unit of spend buys less than the one before: what puts a peak in
/// revenue minus a linear ad cost.
#[test]
fn a_saturating_edge_has_shrinking_marginal_returns() {
    let steps: Vec<f64> = (0..6)
        .map(|k| {
            saturating_demand(50.0 * (k + 1) as f64, 0.25)
                - saturating_demand(50.0 * k as f64, 0.25)
        })
        .collect();
    assert!(steps.windows(2).all(|w| w[1] < w[0]), "{steps:?}");
}

/// Bounded, so a negative coefficient no larger than a half never reaches the floor.
#[test]
fn a_negative_saturating_edge_stays_above_the_floor() {
    let g = graph_from(
        "  lost:\n    driver: outputs.unmet\n    affects: demand\n    lag: 1\n    form: multiply\n    shape: saturating\n    at: 10\n    source: assumed\n    coefficient: -0.3",
        &[],
    )
    .unwrap();
    let coef = coef_frame(1, "lost", -0.3);
    let past = |_: &str, _: usize| Cow::from(vec![1e6]);
    let mut inputs = input_frame(1, 10.0);
    let mut carry = g.carryover(1);
    g.apply(1, &mut inputs, &coef, &past, &mut carry);
    let d = inputs.get("demand").unwrap()[0];
    assert!(d > 4.0 && d < 4.001, "{d}");
    let hits: Vec<(&str, Vec<u64>)> = (g.floored(&carry))
        .map(|(name, rows)| (name, rows.to_vec()))
        .collect();
    assert_eq!(hits, [("lost", vec![0])]);
}

/// At and below the pole the factor is NaN, refused by the step loop, never a sign flip.
#[test]
fn a_saturating_edge_below_the_pole_is_nan() {
    let g = graph_from(SATURATING, &[]).unwrap();
    let coef = coef_frame(1, "ad", 0.25);
    let past = |_: &str, _: usize| Cow::from(vec![-150.0]);
    let mut inputs = input_frame(1, 10.0);
    g.apply(0, &mut inputs, &coef, &past, &mut g.carryover(1));
    assert!(inputs.get("demand").unwrap()[0].is_nan());
}

mod across;
