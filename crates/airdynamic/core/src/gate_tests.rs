use super::*;
use crate::batch::TargetId;
use oxy_airdynamic_wire::world::parse_world;
use std::sync::Arc;

const WORLD: &str = r#"
name: toy
module: ./toy.world.ts
stages:
  - name: daily
    grain: { entity: stores.store, time: sales.day, step: day }
targets:
  - { name: units, stage: daily, actual: sales.units, support: [0, .inf] }
scoring:
  schedule: "0 5 * * *"
  observation_lag: 1d
  settle_after: 2d
  horizons: [1]
  coverage: [0.8]
"#;

/// Settled through t = 11.
const SETTLED: i64 = 11;

fn def() -> WorldDef {
    parse_world(WORLD).unwrap()
}

/// Store A at t = 10, 11, 12 with units 1, null, 3: one settled value, one null, one past
/// `SETTLED`.
fn rows() -> StageRows {
    StageRows {
        entity: vec![Arc::from("A"); 3],
        t: vec![10, 11, 12],
        columns: [(
            "sales.units".to_string(),
            Column::F64(vec![Some(1.0), None, Some(3.0)]),
        )]
        .into(),
    }
}

/// What the built-in module answers for [`rows`].
fn observed() -> ObservedRows {
    ObservedRows {
        entity: vec![Arc::from("A"); 3],
        target: vec![TargetId::from("units"); 3],
        t: vec![10, 11, 12],
        lo: vec![1.0, f64::NEG_INFINITY, 3.0],
        hi: vec![1.0, f64::INFINITY, 3.0],
        kind: vec![
            CensorKind::Exact,
            CensorKind::Missing,
            CensorKind::Unsettled,
        ],
    }
}

fn whys(f: &[GateFailure]) -> Vec<&str> {
    f.iter().map(|f| f.why.as_str()).collect()
}

#[test]
fn a_well_formed_observe_passes() {
    assert_eq!(check_observed(&rows(), &observed(), &def(), SETTLED), []);
}

#[test]
fn a_missing_row_fails() {
    let mut out = observed();
    for col in [&mut out.lo, &mut out.hi] {
        col.pop();
    }
    out.entity.pop();
    out.target.pop();
    out.t.pop();
    out.kind.pop();
    let f = check_observed(&rows(), &out, &def(), SETTLED);
    assert_eq!(whys(&f), ["no row for input row 2 (target units, step 12)"]);
    assert_eq!(f[0].export, "observe");
}

#[test]
fn an_empty_observe_fails_for_every_row() {
    let f = check_observed(&rows(), &ObservedRows::default(), &def(), SETTLED);
    assert_eq!(f.len(), 3, "{f:?}");
}

#[test]
fn a_repeated_or_foreign_row_fails() {
    let mut out = observed();
    out.t[1] = 10;
    let f = check_observed(&rows(), &out, &def(), SETTLED);
    assert_eq!(
        whys(&f),
        [
            "row 1 (target units, step 10) is answered twice",
            "no row for input row 1 (target units, step 11)",
        ]
    );
    let mut out = observed();
    out.entity[0] = Arc::from("Z");
    let f = check_observed(&rows(), &out, &def(), SETTLED);
    assert_eq!(
        f[0].why,
        "row 0 (target units, step 10) is not a row of its input"
    );
}

#[test]
fn lo_above_hi_fails() {
    let mut out = observed();
    out.lo[0] = 2.0;
    let f = check_observed(&rows(), &out, &def(), SETTLED);
    assert_eq!(whys(&f), ["row 0 (target units, step 10) has lo above hi"]);
}

#[test]
fn a_nan_bound_fails() {
    let mut out = observed();
    out.hi[0] = f64::NAN;
    let f = check_observed(&rows(), &out, &def(), SETTLED);
    assert_eq!(whys(&f), ["row 0 (target units, step 10) has a NaN bound"]);
}

#[test]
fn unsettled_inside_the_settled_window_fails() {
    let mut out = observed();
    out.kind[0] = CensorKind::Unsettled;
    let f = check_observed(&rows(), &out, &def(), SETTLED);
    assert_eq!(
        whys(&f),
        ["row 0 (target units, step 10) is at or before settled_through, so cannot be `unsettled`"]
    );
}

#[test]
fn an_exact_row_past_settled_through_fails() {
    let mut out = observed();
    out.kind[2] = CensorKind::Exact;
    let f = check_observed(&rows(), &out, &def(), SETTLED);
    assert_eq!(
        whys(&f),
        [
            "row 2 (target units, step 12) is past settled_through, so must be `unsettled`, not `exact`"
        ]
    );
}

#[test]
fn a_null_past_settled_through_is_missing_and_passes() {
    let mut rows = rows();
    rows.columns.insert(
        "sales.units".into(),
        Column::F64(vec![Some(1.0), None, None]),
    );
    let mut out = observed();
    (out.lo[2], out.hi[2], out.kind[2]) = (f64::NEG_INFINITY, f64::INFINITY, CensorKind::Missing);
    assert_eq!(check_observed(&rows, &out, &def(), SETTLED), []);
    // Null wins over the settlement boundary: `unsettled` is wrong for it.
    out.kind[2] = CensorKind::Unsettled;
    let f = check_observed(&rows, &out, &def(), SETTLED);
    assert_eq!(
        whys(&f),
        ["row 2 (target units, step 12) has a null actual, so must be `missing`, not `unsettled`"]
    );
}

#[test]
fn ragged_columns_fail_once() {
    let mut out = observed();
    out.kind.pop();
    let f = check_observed(&rows(), &out, &def(), SETTLED);
    assert_eq!(whys(&f), ["answered columns of different lengths"]);
}

#[test]
fn failures_stop_at_the_cap() {
    let n = 50;
    let rows = StageRows {
        entity: vec![Arc::from("A"); n],
        t: (0..n as i64).collect(),
        columns: [("sales.units".to_string(), Column::F64(vec![Some(1.0); n]))].into(),
    };
    let f = check_observed(&rows, &ObservedRows::default(), &def(), 1_000);
    assert_eq!(f.len(), MAX_FAILURES);
    let report = GateReport::of(1, [0, 1], n, vec![GateFailure::new("x", "y"); 30]);
    assert_eq!(report.failures.len(), MAX_FAILURES);
    assert!(!report.passed);
    assert!(GateReport::of(1, [0, 1], n, vec![]).passed);
}

#[test]
fn different_bits_fail_check_same() {
    let a = observed();
    assert_eq!(check_same(&a, &a.clone()), None);
    let mut b = a.clone();
    b.lo[0] = 1.0 + f64::EPSILON;
    b.hi[0] = b.lo[0];
    let f = check_same(&a, &b).expect("a difference");
    assert_eq!(f.export, "observe");
    assert!(
        f.why
            .starts_with("two calls with the same seed differ at row 0 (target units, step 10)"),
        "{}",
        f.why
    );
    // -0.0 and 0.0 compare equal but are different bits.
    let (mut x, mut y) = (a.clone(), a.clone());
    (x.lo[0], x.hi[0]) = (0.0, 0.0);
    (y.lo[0], y.hi[0]) = (-0.0, 0.0);
    assert!(check_same(&x, &y).is_some());
    let mut short = a.clone();
    short.t.pop();
    assert!(check_same(&a, &short).is_some());
}

/// The report is stored in Oxy's Postgres: no failure names an entity key.
#[test]
fn no_failure_names_an_entity() {
    let entity: Arc<str> = Arc::from("entity-key-7781");
    let mut rows = rows();
    rows.entity = vec![entity.clone(); 3];
    let mut out = observed();
    out.entity = vec![entity; 3];
    out.lo[0] = 9.0;
    out.t[1] = 99;
    let mut failures = check_observed(&rows, &out, &def(), SETTLED);
    let mut b = out.clone();
    b.hi[2] += 1.0;
    failures.extend(check_same(&out, &b));
    assert!(failures.len() >= 3, "{failures:?}");
    for f in &failures {
        assert!(!f.why.contains("entity-key-7781"), "{}", f.why);
    }
}
