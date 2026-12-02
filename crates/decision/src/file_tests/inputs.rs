//! Platform inputs at resolve: what a `forecast` and a semantic-model input must name.

use super::*;

fn forecast_doc(input_params: &str) -> String {
    let yaml = doc(true, INLINE_PARAMS).replace(
        "inputs: { d: { source: custom } }",
        &format!(
            "inputs: {{ d: {{ source: forecast, measure: t.m, time_dimension: t.day{input_params} }} }}"
        ),
    );
    yaml
}

#[test]
fn forecast_without_error_model_is_refused() {
    let file = parse_file(&forecast_doc("")).unwrap();
    let p = problems(resolve(&file, None));
    assert!(
        p.iter()
            .any(|m| m.contains("inputs.d") && m.contains("error_measure")),
        "{p:?}"
    );
    for ok in [", error_measure: t.past", ", spread: { relative: 0.2 }"] {
        let file = parse_file(&forecast_doc(ok)).unwrap();
        assert!(resolve(&file, None).is_ok(), "{ok}");
    }
    for bad in [
        ", spread: { relative: -1 }",
        ", spread: { relative: .nan }",
        ", spread: {}",
        ", spread: 0.2",
    ] {
        let file = parse_file(&forecast_doc(bad)).unwrap();
        let p = problems(resolve(&file, None));
        assert!(
            p.iter().any(|m| m.contains("inputs.d.spread")),
            "{bad}: {p:?}"
        );
    }
}

#[test]
fn platform_input_without_time_dimension_is_refused() {
    for source in [
        "projection",
        "empirical",
        "forecast, spread: { relative: 0.1 }",
    ] {
        let yaml = doc(true, INLINE_PARAMS).replace(
            "inputs: { d: { source: custom } }",
            &format!("inputs: {{ d: {{ source: {source}, measure: t.m }} }}"),
        );
        let p = problems(resolve(&parse_file(&yaml).unwrap(), None));
        assert!(
            p.iter()
                .any(|m| m.contains("inputs.d") && m.contains("time_dimension")),
            "{source}: {p:?}"
        );
    }
    // A custom input reads nothing, so it needs none.
    assert!(resolve(&parse_file(&doc(true, INLINE_PARAMS)).unwrap(), None).is_ok());
}

fn with_lookback(horizon: usize, lookback: &str) -> Vec<String> {
    let yaml = doc(true, INLINE_PARAMS)
        .replace("length: 6", &format!("length: {horizon}"))
        .replace(
            "inputs: { d: { source: custom } }",
            &format!(
                "inputs: {{ d: {{ source: projection, measure: t.m, time_dimension: t.day, \
                 lookback: {lookback} }} }}"
            ),
        );
    match resolve(&parse_file(&yaml).unwrap(), None) {
        Ok(_) => vec![],
        Err(e) => e.problems,
    }
}

/// Ruling B12′: a declared `lookback` is refused over 5000 steps at resolve, so no history
/// window is ever sized by a huge one; the horizon does not bound it (the pre-fetch cell
/// check bounds the cost).
#[test]
fn a_lookback_past_its_bound_is_refused() {
    assert_eq!(with_lookback(14, "365"), Vec::<String>::new());
    assert_eq!(with_lookback(6, "5000"), Vec::<String>::new());
    assert_eq!(
        with_lookback(6, "5001"),
        ["inputs.d.lookback: 5001 steps is over the limit of 5000"],
    );
    let p = with_lookback(6, "18446744073709551615");
    assert!(p.iter().any(|m| m.contains("inputs.d.lookback")), "{p:?}");
}

/// Ruling B12′: `horizon.length` is refused over 5000 steps at resolve, before any date
/// arithmetic sizes a grid by it.
#[test]
fn a_horizon_past_its_bound_is_refused() {
    let resolved = |length: usize| {
        let yaml = doc(true, INLINE_PARAMS).replace("length: 6", &format!("length: {length}"));
        resolve(&parse_file(&yaml).unwrap(), None)
    };
    assert!(resolved(5000).is_ok());
    let p = problems(resolved(5001));
    assert!(
        p.contains(&"horizon.length 5001 exceeds the limit of 5000 steps".to_string()),
        "{p:?}"
    );
}
