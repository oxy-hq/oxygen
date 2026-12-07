//! Checks compile used to leave to run time or to the stored JSON: goal and constraint
//! metric names (DE-08), non-finite numbers (DE-15) and a seed JS cannot hold (DE-31).

use super::*;

#[test]
fn a_goal_naming_an_unknown_metric_is_refused_at_validate() {
    let p = problems(&FBM.replace(
        "maximize: \"p50(revenue) - p50(storage_cost)\"",
        "maximize: \"p50(revenu) - p50(storage_cost)\"",
    ));
    assert!(
        p.iter()
            .any(|l| l.contains("goal.maximize") && l.contains("unknown metric `revenu`")),
        "{p:?}"
    );
}

#[test]
fn a_constraint_naming_an_unknown_metric_is_refused_at_validate() {
    let p = problems(&FBM.replace("p95(stockout_days) <= 2", "p95(stockout_dayz) <= 2"));
    assert!(
        p.iter()
            .any(|l| l.contains("constraints[0]") && l.contains("unknown metric `stockout_dayz`")),
        "{p:?}"
    );
}

#[test]
fn a_constraint_that_is_not_one_inequality_is_refused_at_validate() {
    let not_a_comparison = problems(&FBM.replace("p95(stockout_days) <= 2", "p95(stockout_days)"));
    assert!(
        not_a_comparison
            .iter()
            .any(|l| l.contains("constraints[0]") && l.contains("one comparison")),
        "{not_a_comparison:?}"
    );
    let equality = problems(&FBM.replace("p95(stockout_days) <= 2", "p95(stockout_days) == 2"));
    assert!(
        equality
            .iter()
            .any(|l| l.contains("constraints[0]") && l.contains("equality")),
        "{equality:?}"
    );
}

#[test]
fn a_goal_reading_a_bare_name_is_refused_at_validate() {
    let p = problems(&FBM.replace(
        "maximize: \"p50(revenue) - p50(storage_cost)\"",
        "maximize: \"revenue\"",
    ));
    assert!(p.iter().any(|l| l.contains("goal.maximize")), "{p:?}");
}

#[test]
fn the_design_goal_and_constraint_still_validate() {
    parse(FBM).unwrap();
    parse(AD_EDGES).unwrap();
}

#[test]
fn a_non_finite_step_is_refused() {
    let p = problems(&FBM.replace("step: 5, default: 75", "step: .inf, default: 75"));
    assert!(
        p.iter().any(|l| l.contains("parameters.fbmSharePct.step")),
        "{p:?}"
    );
}

#[test]
fn a_non_finite_at_is_refused() {
    let p = problems(&AD_EDGES.replace("at: 100", "at: .inf"));
    assert!(
        p.iter().any(|l| l.contains("causal.ad_uplift_a.at")),
        "{p:?}"
    );
}

#[test]
fn a_non_finite_coefficient_is_refused() {
    let fixed = problems(&AD_EDGES.replace(
        "coefficient: { low: 0.10, likely: 0.25, high: 0.40 }",
        "coefficient: .nan",
    ));
    assert!(
        fixed
            .iter()
            .any(|l| l.contains("causal.ad_uplift_a.coefficient") && l.contains("finite")),
        "{fixed:?}"
    );
    let range = problems(&AD_EDGES.replace(
        "coefficient: { low: 0.10, likely: 0.25, high: 0.40 }",
        "coefficient: { low: -.inf, likely: 0.25, high: .inf }",
    ));
    assert!(
        range
            .iter()
            .any(|l| l.contains("causal.ad_uplift_a.coefficient") && l.contains("finite")),
        "{range:?}"
    );
}

#[test]
fn a_seed_javascript_cannot_hold_exactly_is_refused() {
    let max_safe = (1u64 << 53) - 1;
    let ok = FBM.replace("seed: 42", &format!("seed: {max_safe}"));
    assert_eq!(parse(&ok).unwrap().seed, max_safe);
    let p = problems(&FBM.replace("seed: 42", &format!("seed: {}", max_safe + 1)));
    assert!(p.iter().any(|l| l.contains("seed")), "{p:?}");
}
