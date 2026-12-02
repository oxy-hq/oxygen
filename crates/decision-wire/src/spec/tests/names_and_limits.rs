//! Refusals for sizes the run would allocate, colliding keys and malformed names.

use super::*;

fn has(p: &[String], all: &[&str]) -> bool {
    p.iter().any(|l| all.iter().all(|w| l.contains(w)))
}

#[test]
fn a_stepped_number_with_too_many_levels_is_refused() {
    let bad = FBM.replace(
        "fbmSharePct: { type: number, min: 50, max: 100, step: 5, default: 75 }",
        "fbmSharePct: { type: number, min: 0, max: 1000000, step: 0.000001, default: 0 }",
    );
    let p = problems(&bad);
    assert!(
        has(&p, &["parameters.fbmSharePct", "levels", "10000"]),
        "{p:?}"
    );
    // At the limit is fine: 0..=9999 is 10 000 levels.
    let ok = FBM.replace(
        "fbmSharePct: { type: number, min: 50, max: 100, step: 5, default: 75 }",
        "fbmSharePct: { type: number, min: 0, max: 9999, step: 1, default: 0 }",
    );
    parse(&ok).unwrap();
    // A span that overflows to infinity counts as too many.
    let inf = FBM.replace(
        "fbmSharePct: { type: number, min: 50, max: 100, step: 5, default: 75 }",
        "fbmSharePct: { type: number, min: -1.0e308, max: 1.0e308, step: 1, default: 0 }",
    );
    assert!(has(&problems(&inf), &["parameters.fbmSharePct", "levels"]));
}

#[test]
fn a_history_longer_than_the_limit_is_refused() {
    let p = problems(&FBM.replace("  length: 90\n  series", "  length: 10001\n  series"));
    assert!(has(&p, &["history.length", "10001", "10000"]), "{p:?}");
    parse(&FBM.replace("  length: 90\n  series", "  length: 10000\n  series")).unwrap();
}

#[test]
fn colliding_or_degenerate_quantile_keys_are_refused() {
    let p = problems(&FBM.replace("quantiles: [0.05, 0.5, 0.95]", "quantiles: [0.5, 0.501]"));
    assert!(has(&p, &["quantiles", "0.501", "p50"]), "{p:?}");
    let p = problems(&FBM.replace("quantiles: [0.05, 0.5, 0.95]", "quantiles: [0.001, 0.999]"));
    assert!(has(&p, &["quantiles", "0.001", "p0"]), "{p:?}");
    assert!(has(&p, &["quantiles", "0.999", "p100"]), "{p:?}");
    parse(&FBM.replace(
        "quantiles: [0.05, 0.5, 0.95]",
        "quantiles: [0.01, 0.5, 0.99]",
    ))
    .unwrap();
}

#[test]
fn shape_or_at_on_an_add_action_edge_is_refused() {
    let p = problems(&AD_EDGES.replace("form: multiply", "form: add"));
    assert!(
        has(&p, &["causal.ad_uplift_a", "form: add", "shape"]),
        "{p:?}"
    );
    let add_plain = AD_EDGES
        .replace("form: multiply", "form: add")
        .replace("    shape: diminishing\n", "")
        .replace("    at: 100\n", "");
    parse(&add_plain).unwrap();
}

#[test]
fn names_must_be_identifiers() {
    let bad = FBM
        .replace("  demand_fbm:\n", "  demand/fbm:\n")
        .replace("affects: demand_fbm", "affects: demand/fbm")
        .replace("  fba_on_hand: int", "  fba-on-hand: int")
        .replace("on_hand_units]", "on_hand_units, 2x]")
        .replace("allowZero:", "allow.zero:")
        .replace("  fbm_unmet_lost:", "  fbm unmet:")
        .replace("  revenue: { sum", "  rev%: { sum");
    let p = problems(&bad);
    for (field, name) in [
        ("inputs", "demand/fbm"),
        ("state", "fba-on-hand"),
        ("outputs", "2x"),
        ("parameters", "allow.zero"),
        ("causal", "fbm unmet"),
        ("metrics", "rev%"),
    ] {
        assert!(
            has(&p, &[field, &format!("`{name}`"), "identifier"]),
            "{name}: {p:?}"
        );
    }
}

#[test]
fn per_entity_other_than_a_boolean_is_refused() {
    let p = problems(&FBM.replace("default: 3 }", "default: 3, per_entity: yes }"));
    assert!(has(&p, &["parameters.coverMinDays.per_entity"]), "{p:?}");
    let p = problems(&FBM.replace("default: 3 }", "default: 3, per_entity: 1 }"));
    assert!(has(&p, &["parameters.coverMinDays.per_entity"]), "{p:?}");
    parse(&FBM.replace("default: 3 }", "default: 3, per_entity: false }")).unwrap();
}

/// `backtest.compare` maps declared outputs to `view.measure` names, under a time dimension.
#[test]
fn backtest_compare_names_outputs_and_measures() {
    let with =
        |block: &str| AD_EDGES.replace("outputs: [sold]", &format!("outputs: [sold]\n{block}"));
    let ok = parse(&with(
        "backtest: { time_dimension: day, compare: { sold: sales.units } }",
    ))
    .unwrap();
    let b = ok.backtest.expect("the block parses");
    assert_eq!(b.compare["sold"], "sales.units");
    let p = parse(&with(
        "backtest: { time_dimension: day, compare: { lost: sales.units, sold: units } }",
    ))
    .unwrap_err()
    .problems;
    assert!(
        p.iter().any(|l| l.contains("`lost` is not an output")),
        "{p:?}"
    );
    assert!(
        p.iter()
            .any(|l| l.contains("`units` is not a `view.measure`")),
        "{p:?}"
    );
}
