//! `across:` edges: the signal summed over the entity's group in each (candidate, scenario)
//! block, without the entity for `of: others`.

use super::*;

const OWN: &str = "  uplift:\n    action: spend\n    affects: demand\n    form: add\n    source: assumed\n    coefficient: 0.1";

fn across_edge(of: &str) -> String {
    format!(
        "  uplift:\n    action: spend\n    affects: demand\n    form: add\n    source: assumed\n    coefficient: 0.1\n    across: {{ group_by: family, of: {of} }}"
    )
}

fn families(codes: &[f64]) -> Frame {
    let mut f = Frame::new(codes.len());
    f.insert("family", codes.to_vec()).unwrap();
    f
}

fn run(g: &CausalGraph, codes: &[f64], spend: Vec<f64>) -> Vec<f64> {
    let rows = spend.len();
    let carry = g.carryover(rows);
    let mut carry = g.grouped(carry, &families(codes)).unwrap();
    let coef = coef_frame(rows, "uplift", 0.1);
    let past = move |_: &str, _: usize| Cow::from(spend.clone());
    let mut inputs = input_frame(rows, 100.0);
    g.apply(0, &mut inputs, &coef, &past, &mut carry);
    inputs.get("demand").unwrap().to_vec()
}

/// Every entity in a group of its own: `of: all` is exactly the edge without `across`.
#[test]
fn a_group_of_one_with_all_is_todays_edge() {
    let spend = vec![10.0, 20.0, 30.0, 40.0, 50.0, 60.0];
    let own = graph_from(OWN, &[]).unwrap();
    let today = run(&own, &[1.0, 2.0, 3.0], spend.clone());
    let grouped = graph_from(&across_edge("all"), &[]).unwrap();
    assert_eq!(run(&grouped, &[1.0, 2.0, 3.0], spend), today);
}

/// A group of one has no others, so `of: others` moves nothing.
#[test]
fn a_group_of_one_has_no_others() {
    let g = graph_from(&across_edge("others"), &[]).unwrap();
    assert_eq!(run(&g, &[1.0, 2.0], vec![10.0, 20.0]), [100.0, 100.0]);
}

/// Two blocks of three entities, entities 0 and 2 one family: each reads the other's
/// spend in its own block only, and entity 1 (alone) reads nothing.
#[test]
fn others_sums_the_group_within_each_block() {
    let g = graph_from(&across_edge("others"), &[]).unwrap();
    let spend = vec![10.0, 20.0, 30.0, 100.0, 200.0, 300.0];
    let demand = run(&g, &[7.0, 8.0, 7.0], spend);
    assert_eq!(demand, [103.0, 100.0, 101.0, 130.0, 100.0, 110.0]);
}

#[test]
fn all_includes_the_entity() {
    let g = graph_from(&across_edge("all"), &[]).unwrap();
    let demand = run(&g, &[7.0, 8.0, 7.0], vec![10.0, 20.0, 30.0]);
    assert_eq!(demand, [104.0, 102.0, 104.0]);
}

/// `-0.0` and `0.0` are one family.
#[test]
fn signed_zero_is_one_group() {
    let g = graph_from(&across_edge("others"), &[]).unwrap();
    assert_eq!(run(&g, &[0.0, -0.0], vec![10.0, 20.0]), [102.0, 101.0]);
}

#[test]
fn a_missing_or_non_finite_group_attribute_is_refused() {
    let g = graph_from(&across_edge("others"), &[]).unwrap();
    let mut other = Frame::new(2);
    other.insert("size", vec![1.0, 2.0]).unwrap();
    let err = g.grouped(g.carryover(2), &other).unwrap_err();
    assert!(err.contains("`family` is not an attribute"), "{err}");
    let err = g
        .grouped(g.carryover(2), &families(&[1.0, f64::NAN]))
        .unwrap_err();
    assert!(err.contains("NaN for entity 1"), "{err}");
}

/// Assumed only, and never beside a per-entity search.
#[test]
fn across_is_refused_with_a_fitted_source_or_a_per_entity_search() {
    let fitted = "  uplift:\n    action: spend\n    affects: demand\n    form: add\n    source: fitted\n    measure: sales.units\n    driver_measure: ads.spend\n    time_dimension: day\n    across: { group_by: family }";
    let err = spec_parse(fitted, "").unwrap_err().to_string();
    assert!(err.contains("must be source: assumed"), "{err}");
    let err = spec_parse(&across_edge("others"), ", per_entity: true")
        .unwrap_err()
        .to_string();
    assert!(err.contains("per_entity search cannot run beside"), "{err}");
    assert!(spec_parse(&across_edge("others"), "").is_ok());
}
