//! Which keys each edge `source` needs, and which it refuses because nothing would read them.

use super::*;

const ASSUMED: &str = "    source: assumed\n";
const COEF: &str = "    coefficient: { low: 0.10, likely: 0.25, high: 0.40 }\n";

fn fitted(extra: &str) -> String {
    AD_EDGES.replace(COEF, "").replace(
        ASSUMED,
        &format!("    source: fitted\n    measure: sales.units_a\n{extra}"),
    )
}

#[test]
fn a_fitted_edge_parses_with_its_histories() {
    let spec = parse(&fitted(
        "    driver_measure: ads.spend\n    time_dimension: day\n    lookback: 365\n    fit_only_when: in_stock\n",
    ))
    .unwrap();
    let e = &spec.causal[0].1;
    assert_eq!(e.source, EdgeSource::Fitted);
    assert_eq!(e.driver_measure.as_deref(), Some("ads.spend"));
    assert_eq!(e.lookback, Some(365));
}

#[test]
fn a_fitted_edge_needs_both_histories_and_takes_no_coefficient() {
    let p = problems(&fitted(""));
    for want in ["needs `driver_measure`", "needs `time_dimension`"] {
        assert!(p.iter().any(|l| l.contains(want)), "{want}: {p:?}");
    }
    let p = problems(&fitted(
        "    driver_measure: ads.spend\n    time_dimension: day\n    coefficient: 0.2\n",
    ));
    assert!(
        p.iter().any(|l| l.contains("`coefficient` is not read")),
        "{p:?}"
    );
    let p = problems(&fitted(
        "    driver_measure: ads.spend\n    time_dimension: day\n    lookback: 0\n",
    ));
    assert!(
        p.iter().any(|l| l.contains("lookback must be > 0")),
        "{p:?}"
    );
}

#[test]
fn an_assumed_edge_refuses_the_fit_keys() {
    let p = problems(&AD_EDGES.replace(
        ASSUMED,
        "    source: assumed\n    driver_measure: ads.spend\n",
    ));
    assert!(
        p.iter()
            .any(|l| l.contains("`driver_measure` is read only")),
        "{p:?}"
    );
}

fn measured(drop: &str) -> String {
    AD_EDGES.replace(COEF, "").replace(drop, "").replace(
        ASSUMED,
        "    source: measured\n    measure: sales.units_a\n    driver_measure: ads.spend\n",
    )
}

/// A measured multiply edge reads an experiment's lift per unit and turns it into `c` at
/// the edge's `at`, so it needs one; an add edge takes the per-unit slope as it is.
#[test]
fn a_measured_multiply_edge_needs_its_at() {
    let ok = parse(&measured("NONE"));
    assert!(ok.is_ok(), "{:?}", ok.err());
    let p = problems(&measured("    at: 100\n"));
    assert!(p.iter().any(|l| l.contains("needs `at`")), "{p:?}");
}

#[test]
fn the_saturating_shape_parses() {
    let spec = parse(&AD_EDGES.replace("shape: diminishing", "shape: saturating")).unwrap();
    assert_eq!(spec.causal[0].1.shape, Some(Shape::Saturating));
}

#[test]
fn a_fitted_edges_lookback_is_bounded_like_an_inputs() {
    let p = problems(&fitted(
        "    driver_measure: ads.spend\n    time_dimension: day\n    lookback: 5001\n",
    ));
    assert!(
        p.iter().any(|l| l.contains("over the limit of 5000")),
        "{p:?}"
    );
}
