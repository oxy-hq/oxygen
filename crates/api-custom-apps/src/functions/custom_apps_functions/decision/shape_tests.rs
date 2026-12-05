//! What a decision module answers that the engine refuses: wrong lengths,
//! `NaN`, non-numbers, an oversized buffer, and the row a throw names.

use oxy_surface_core::decision_seam::DecisionCallError;

use super::tests::{batch, open};

#[test]
fn wrong_length_column_is_a_shape_error() {
    let iso = open("export function p(b){return {action:{x:[1,2]}}}");
    let input = batch(0.0, 3, &[]);
    match iso.call("p", input.0, input.1) {
        Err(DecisionCallError::Shape { export, why }) => {
            assert_eq!(export, "p");
            assert!(why.contains("action.x"), "names the column: {why}");
            assert!(
                why.contains('2') && why.contains('3'),
                "says both lengths: {why}"
            );
        }
        other => panic!("expected a shape error, got {other:?}"),
    }
}

#[test]
fn decision_nan_and_non_numbers_are_shape_errors() {
    let iso = open(
        r#"
        export function nan(b){return {action:{x:[1, NaN, 3]}}}
        export function text(b){return {action:{x:[1, "2", 3]}}}
        export function flat(b){return [1,2,3]}
        "#,
    );
    for (export, needle) in [
        ("nan", "NaN"),
        ("text", "not a number"),
        ("flat", "column groups"),
    ] {
        let input = batch(0.0, 3, &[]);
        match iso.call(export, input.0, input.1) {
            Err(DecisionCallError::Shape { why, .. }) => {
                assert!(why.contains(needle), "{export}: {why}")
            }
            other => panic!("{export}: expected a shape error, got {other:?}"),
        }
    }
    let input = batch(0.0, 3, &[]);
    assert!(
        matches!(
            iso.call("missing", input.0, input.1),
            Err(DecisionCallError::Shape { .. })
        ),
        "a missing export is a shape error"
    );
}

#[test]
fn row_error_carries_row() {
    let iso = open(
        r#"
        class DecisionRowError extends Error {
            name = "DecisionRowError";
            constructor(row, message) { super(message); this.row = row; }
        }
        export function rowed(b){ throw new DecisionRowError(2, "no stock for 72HA-108"); }
        export function plain(b){ throw new Error("boom"); }
        "#,
    );
    let input = batch(0.0, 3, &[]);
    assert_eq!(
        iso.call("rowed", input.0, input.1),
        Err(DecisionCallError::Thrown {
            export: "rowed".into(),
            row: Some(2),
            why: "no stock for 72HA-108".into(),
        })
    );
    let input = batch(0.0, 3, &[]);
    match iso.call("plain", input.0, input.1) {
        Err(DecisionCallError::Thrown { export, row, why }) => {
            assert_eq!((export.as_str(), row), ("plain", None));
            assert!(why.starts_with("boom"), "{why}");
            assert!(
                why.contains("oxy:decision"),
                "carries the throwing frame: {why}"
            );
        }
        other => panic!("expected a throw, got {other:?}"),
    }
}

#[test]
fn decision_row_error_outside_the_batch_names_no_row() {
    let iso = open(
        r#"
        class DecisionRowError extends Error {
            name = "DecisionRowError";
            constructor(row, message) { super(message); this.row = row; }
        }
        export function past(b){ throw new DecisionRowError(3, "past the end"); }
        export function inf(b){ throw new DecisionRowError(Infinity, "not a row"); }
        "#,
    );
    for export in ["past", "inf"] {
        let input = batch(0.0, 3, &[]);
        match iso.call(export, input.0, input.1) {
            Err(DecisionCallError::Thrown { row, .. }) => assert_eq!(row, None, "{export}"),
            other => panic!("{export}: expected a throw, got {other:?}"),
        }
    }
}

#[test]
fn decision_oversized_return_is_refused_before_it_is_copied() {
    // The module lies about its columns by replacing JSON.stringify, which the
    // bootstrap packs its header with: the header declares one value, the
    // buffer carries 65 537. The op refuses on the declared size.
    let iso = open(
        r#"
        const real = JSON.stringify;
        export function big(b) {
            JSON.stringify = (v) => (v && v.columns ? '{"columns":{"a":{"x":[0,1]}}}' : real(v));
            return { a: { x: [1] }, c: { y: new Float64Array(1 << 16) } };
        }
        "#,
    );
    let input = batch(0.0, 1, &[]);
    match iso.call("big", input.0, input.1) {
        Err(DecisionCallError::Shape { why, .. }) => {
            assert!(why.contains("524296 bytes"), "says how big: {why}");
            assert!(why.contains("at most 8"), "says the declared cap: {why}");
        }
        other => panic!("expected a shape error, got {other:?}"),
    }
}
