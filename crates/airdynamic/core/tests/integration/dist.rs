use oxy_airdynamic::dist::{Dists, DistsBuf, Intervals, Support, exceed_prob, quantile_at};
use oxy_airdynamic::error::{IssueCode, KernelError};
use oxy_airdynamic::score::log_score;
use oxy_airdynamic::validate::validate;
use proptest::prelude::*;

const INF: f64 = f64::INFINITY;

fn buf(levels: &[f64], values: &[f64], lo: f64, hi: f64) -> DistsBuf {
    DistsBuf {
        levels: levels.to_vec(),
        values: values.to_vec(),
        support: Support { lo, hi },
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12
}

#[test]
fn interior_is_piecewise_linear() {
    let b = buf(&[0.1, 0.5, 0.9], &[10.0, 20.0, 40.0], 0.0, INF);
    let f = b.view().row(0);
    assert!(near(f.cdf(15.0), 0.3), "{}", f.cdf(15.0));
    assert!(near(f.cdf(30.0), 0.7), "{}", f.cdf(30.0));
    assert_eq!(f.cdf(10.0), 0.1);
    assert_eq!(f.cdf(-1.0), 0.0);
    // An interior non-atom knot takes the slope of the segment to its right.
    assert!(near(f.density(20.0), 0.4 / 20.0));
}

#[test]
fn finite_floor_ramps_linearly_from_zero() {
    let b = buf(&[0.1, 0.5, 0.9], &[10.0, 20.0, 40.0], 0.0, INF);
    let f = b.view().row(0);
    assert!(near(f.cdf(5.0), 0.05));
    assert!(near(f.quantile(0.05), 5.0));
    assert!(near(f.density(5.0), 0.01));
}

#[test]
fn floor_atom() {
    let b = buf(&[0.1, 0.5, 0.9], &[0.0, 0.0, 5.0], 0.0, INF);
    let f = b.view().row(0);
    assert_eq!(f.mass(0.0), 0.5);
    assert_eq!(f.density(0.0), 0.0);
    assert!(near(f.density(2.5), 0.4 / 5.0));
    assert_eq!(f.cdf(0.0), 0.5);
    assert_eq!(f.cdf_left(0.0), 0.0);
    assert_eq!(f.mass(1.0), 0.0);
    assert_eq!(f.quantile(0.3), 0.0);
    assert!(f.density(0.0).is_finite());
}

#[test]
fn unbounded_tails() {
    let b = buf(&[0.25, 0.75], &[-1.0, 1.0], -INF, INF);
    let f = b.view().row(0);
    let beta = 2.0 / 3f64.ln();
    assert!(near(f.cdf(-3.0), 0.25 * (-2.0 / beta).exp()));
    assert!(near(1.0 - f.cdf(3.0), 0.25 * (-2.0 / beta).exp()));
    assert_eq!(f.cdf_left(-1.0), f.cdf(-1.0));
    assert!(near(f.quantile(0.01), -1.0 + beta * (0.01f64 / 0.25).ln()));
    assert_eq!(f.quantile(0.0), -INF);
    assert_eq!(f.quantile(1.0), INF);
    assert!(f.density(-3.0) > 0.0 && f.density(3.0) > 0.0);
}

fn assert_finite_everywhere(f: &oxy_airdynamic::dist::Cdf, ys: &[f64]) {
    for &y in ys {
        for v in [f.cdf(y), f.cdf_left(y), f.mass(y), f.density(y)] {
            assert!(v.is_finite(), "non-finite at {y}");
        }
    }
    for p in [0.001, 0.1, 0.25, 0.5, 0.75, 0.9, 0.999] {
        assert!(!f.quantile(p).is_nan());
    }
}

#[test]
fn beta_zero_is_an_atom() {
    let b = buf(&[0.25, 0.5, 0.75], &[1.0, 1.0, 3.0], -INF, INF);
    let f = b.view().row(0);
    assert_finite_everywhere(&f, &[-5.0, 0.999, 1.0, 1.001, 2.0, 3.0, 9.0]);
    assert_eq!(f.cdf_left(1.0), 0.0);
    assert_eq!(f.density(1.0), 0.0);
    assert_eq!(f.mass(1.0), 0.5); // the tie run (τ 0.25 to 0.5) plus the tail mass τ_1
    assert_eq!(f.cdf(1.0), 0.5);
    assert_eq!(f.quantile(0.1), 1.0);
}

#[test]
fn single_level_is_an_atom() {
    let b = buf(&[0.3], &[7.0], -INF, INF);
    let f = b.view().row(0);
    assert_finite_everywhere(&f, &[-5.0, 6.9, 7.0, 7.1, 20.0]);
    assert_eq!(f.cdf_left(7.0), 0.0);
    assert_eq!(f.cdf(7.0), 1.0);
    assert_eq!(f.mass(7.0), 1.0);
    assert_eq!(f.quantile(0.3), 7.0);

    // Finite floor: linear from the bound to q_1, then an atom for the rest.
    let b = buf(&[0.3], &[7.0], 0.0, INF);
    let f = b.view().row(0);
    assert!(near(f.cdf(3.5), 0.15));
    assert!(near(f.mass(7.0), 0.7));
    assert_finite_everywhere(&f, &[-1.0, 0.0, 3.5, 7.0, 8.0]);
}

#[test]
fn finite_ceiling_mirrors_the_floor() {
    let b = buf(&[0.1, 0.5, 0.9], &[2.0, 4.0, 10.0], 0.0, 20.0);
    let f = b.view().row(0);
    assert!(near(f.cdf(15.0), 0.95));
    assert_eq!(f.cdf(20.0), 1.0);
    assert_eq!(f.density(25.0), 0.0);
    // F ramps linearly into the ceiling, so the last segment's slope holds at it.
    assert!(near(f.density(20.0), 0.01), "{}", f.density(20.0));
    let b = buf(&[0.1, 0.5, 0.9], &[2.0, 4.0, 20.0], 0.0, 20.0);
    let f = b.view().row(0);
    // An atom at the ceiling carries the mass, so the density there is 0.
    assert_eq!(f.density(20.0), 0.0);
    assert!(near(f.mass(20.0), 0.1));
    assert_eq!(f.cdf_left(20.0), 0.9);
}

fn row_strategy() -> impl Strategy<Value = (Vec<f64>, Vec<f64>, f64, f64)> {
    (
        prop::collection::btree_set(1u32..100, 1..=9),
        prop::collection::vec(0u32..=20, 9),
        0usize..3,
        0u32..20,
    )
        .prop_map(|(lv, vals, kind, extra)| {
            let levels: Vec<f64> = lv.iter().map(|&i| i as f64 / 100.0).collect();
            let mut vs: Vec<f64> = vals[..levels.len()]
                .iter()
                .map(|&v| v as f64 * 0.5)
                .collect();
            vs.sort_by(f64::total_cmp);
            let (lo, hi) = match kind {
                0 => (-INF, INF),
                1 => (0.0, INF),
                _ => (0.0, 10.0 + extra as f64),
            };
            (levels, vs, lo, hi)
        })
}

proptest! {
    #[test]
    fn quantile_inverts_cdf_on_the_interior(
        (levels, vs, lo, hi) in row_strategy(),
        u in 0.0f64..1.0,
    ) {
        let b = buf(&levels, &vs, lo, hi);
        let f = b.view().row(0);
        let k = levels.len();
        prop_assume!(k >= 2);
        let p = levels[0] + u * (levels[k - 1] - levels[0]);
        prop_assume!(p > levels[0] && p < levels[k - 1]);
        let y = f.quantile(p);
        if f.mass(y) == 0.0 {
            prop_assert!((f.cdf(y) - p).abs() <= 1e-12, "cdf({y}) = {} vs {p}", f.cdf(y));
        } else {
            // p falls inside an atom's jump: the quantile is the atom's location.
            prop_assert!(f.cdf_left(y) < p + 1e-12 && p <= f.cdf(y) + 1e-12);
        }
    }

    #[test]
    fn quantile_is_the_generalised_inverse_everywhere(
        (levels, vs, lo, hi) in row_strategy(),
        p in 0.001f64..0.999,
    ) {
        let b = buf(&levels, &vs, lo, hi);
        let f = b.view().row(0);
        let y = f.quantile(p);
        prop_assert!(!y.is_nan());
        prop_assert!(f.cdf(y) >= p - 1e-12, "F({y}) = {} < {p}", f.cdf(y));
        prop_assert!(f.cdf_left(y) <= p + 1e-12, "F({y}-) = {} > {p}", f.cdf_left(y));
        prop_assert!(f.density(y).is_finite());
    }
}

#[test]
fn quantile_just_above_the_top_level_is_finite() {
    let b = buf(&[0.1, 0.3], &[1.0, 2.0], -INF, INF);
    let f = b.view().row(0);
    let y = f.quantile(0.30000000000000004);
    assert!(y.is_finite() && (y - 2.0).abs() < 1e-6, "{y}");
}

#[test]
fn quantile_at_refuses_probs_outside_the_open_interval() {
    let b = buf(&[0.1, 0.5], &[1.0, 2.0], -INF, INF);
    for p in [0.0, 1.0, -0.5, 1.5, f64::NAN] {
        assert!(
            matches!(
                quantile_at(&b.view(), &[0.5, p]),
                Err(KernelError::Param(_))
            ),
            "{p}"
        );
    }
    assert!(quantile_at(&b.view(), &[0.5]).is_ok());
}

proptest! {
    #[test]
    fn quantile_is_finite_inside_the_unit_interval_on_infinite_support(
        (levels, vs, _lo, _hi) in row_strategy(),
        u in 0.0f64..1.0,
    ) {
        for (lo, hi) in [(-INF, INF), (0.0, INF), (-INF, 100.0)] {
            let b = buf(&levels, &vs, lo, hi);
            let f = b.view().row(0);
            let mut ps = vec![u.clamp(1e-300, 1.0 - 1e-16)];
            for &t in &levels {
                ps.extend([t, t.next_up(), t.next_down()]);
            }
            for p in ps.into_iter().filter(|&p| p > 0.0 && p < 1.0) {
                prop_assert!(f.quantile(p).is_finite(), "quantile({p}) on ({lo},{hi})");
            }
        }
    }
}

#[test]
fn batch_helpers() {
    let b = buf(
        &[0.1, 0.5, 0.9],
        &[10.0, 20.0, 40.0, 0.0, 0.0, 5.0],
        0.0,
        INF,
    );
    let d = b.view();
    assert_eq!(d.n().unwrap(), 2);
    let q = quantile_at(&d, &[0.5, 0.9]).unwrap();
    assert_eq!(q, vec![20.0, 40.0, 0.0, 5.0]);
    let e = exceed_prob(&d, &[20.0, 0.0]).unwrap();
    assert!(near(e[0], 0.5) && near(e[1], 0.5));
    assert!(matches!(
        exceed_prob(&d, &[1.0]),
        Err(KernelError::Shape { .. })
    ));
    assert!(matches!(
        quantile_at(&d, &[f64::NAN]),
        Err(KernelError::Param(_))
    ));
    let empty = buf(&[0.1, 0.5], &[], 0.0, INF);
    assert_eq!(empty.view().n().unwrap(), 0);
    assert!(quantile_at(&empty.view(), &[0.5]).unwrap().is_empty());
}

#[test]
fn n_rejects_bad_levels_and_shapes() {
    let s = Support { lo: 0.0, hi: INF };
    let bad = |levels: &[f64], values: &[f64]| {
        Dists {
            levels,
            values,
            support: s,
        }
        .n()
    };
    assert!(matches!(bad(&[], &[]), Err(KernelError::Param(_))));
    assert!(matches!(
        bad(&[0.5, 0.5], &[1.0, 2.0]),
        Err(KernelError::Param(_))
    ));
    assert!(matches!(
        bad(&[0.6, 0.5], &[1.0, 2.0]),
        Err(KernelError::Param(_))
    ));
    assert!(matches!(
        bad(&[0.0, 0.5], &[1.0, 2.0]),
        Err(KernelError::Param(_))
    ));
    assert!(matches!(
        bad(&[0.5, 1.0], &[1.0, 2.0]),
        Err(KernelError::Param(_))
    ));
    assert!(matches!(
        bad(&[0.2, 0.5], &[1.0, 2.0, 3.0]),
        Err(KernelError::Shape { .. })
    ));
}

#[test]
fn validate_flags_each_issue() {
    let levels = [0.25, 0.75];
    // Rows: clean, NaN, decreasing, tie (valid), below floor, infinite quantile, outside+nan priority.
    let values = [
        1.0,
        2.0, //
        f64::NAN,
        2.0, //
        3.0,
        2.0, //
        2.0,
        2.0, //
        -1.0,
        2.0, //
        1.0,
        INF, //
        f64::NAN,
        -5.0,
    ];
    let b = buf(&levels, &values, 0.0, INF);
    let issues = validate(&b.view(), None).unwrap();
    let got: Vec<(u32, IssueCode)> = issues.iter().map(|i| (i.row, i.code)).collect();
    assert_eq!(
        got,
        vec![
            (1, IssueCode::NanValue),
            (2, IssueCode::NonMonotoneQuantiles),
            (4, IssueCode::QuantileOutsideSupport),
            (5, IssueCode::QuantileOutsideSupport),
            (6, IssueCode::NanValue),
        ]
    );

    let clean = buf(&levels, &[1.0, 2.0, 3.0, 3.0], 0.0, INF);
    let lo = [0.0, 5.0, -INF, f64::NAN, 1.0, -9.0];
    let hi = [1.0, 1.0, INF, 2.0, 1.0, -1.0];
    let b = buf(&levels, &[1.0, 2.0].repeat(6), 0.0, INF);
    let obs = Intervals { lo: &lo, hi: &hi };
    let got: Vec<(u32, IssueCode)> = validate(&b.view(), Some(&obs))
        .unwrap()
        .iter()
        .map(|i| (i.row, i.code))
        .collect();
    assert_eq!(
        got,
        vec![
            (1, IssueCode::LoAboveHi),
            (3, IssueCode::NanValue),
            (5, IssueCode::ObsOutsideSupport),
        ]
    );
    assert!(validate(&clean.view(), None).unwrap().is_empty());
    let short = Intervals {
        lo: &lo[..1],
        hi: &hi[..1],
    };
    assert!(matches!(
        validate(&clean.view(), Some(&short)),
        Err(KernelError::Shape { .. })
    ));
}

/// I2: `exceed_prob` 50 decay lengths past `q_K` is the tail mass itself, not `1 − 1 = 0`.
#[test]
fn exceed_prob_far_in_the_upper_tail_is_positive() {
    let b = buf(&[0.1, 0.5, 0.9], &[0.0, 10.0, 20.0], -INF, INF);
    let beta = 10.0 / (0.5f64 / 0.1).ln();
    let e = exceed_prob(&b.view(), &[20.0 + 50.0 * beta]).unwrap();
    let want = 0.1 * (-50.0f64).exp();
    assert!(e[0] > 0.0 && ((e[0] - want) / want).abs() < 1e-9, "{e:?}");
}

#[test]
fn validate_flags_infinite_point_observations() {
    let b = buf(&[0.5], &[1.0, 1.0], -INF, INF);
    let obs = Intervals {
        lo: &[INF, -INF],
        hi: &[INF, -INF],
    };
    let issues = validate(&b.view(), Some(&obs)).unwrap();
    assert_eq!(issues.len(), 2);
    assert!(
        issues
            .iter()
            .all(|i| i.code == IssueCode::ObsOutsideSupport)
    );
}

/// M3: a NaN threshold names its row; M7: a NaN or inverted support is a parameter error.
#[test]
fn exceed_prob_nan_threshold_and_bad_support() {
    let b = buf(&[0.1, 0.5, 0.9], &[1.0, 2.0, 3.0].repeat(2), 0.0, INF);
    assert!(matches!(
        exceed_prob(&b.view(), &[1.0, f64::NAN]),
        Err(KernelError::InvalidRow { row: 1, .. })
    ));
    for (lo, hi) in [(f64::NAN, 1.0), (0.0, f64::NAN), (2.0, 1.0)] {
        let d = Dists {
            levels: &[0.5],
            values: &[],
            support: Support { lo, hi },
        };
        assert!(matches!(d.n(), Err(KernelError::Param(_))), "({lo}, {hi})");
    }
}

#[test]
fn survival_matches_one_minus_cdf_in_the_body() {
    let b = buf(&[0.1, 0.5, 0.9], &[0.0, 0.0, 20.0], 0.0, INF);
    let f = b.view().row(0);
    for y in [-1.0, 0.0, 5.0, 20.0, 25.0] {
        assert!(near(f.sf(y), 1.0 - f.cdf(y)), "sf({y})");
        assert!(near(f.sf_left(y), 1.0 - f.cdf_left(y)), "sf_left({y})");
    }
    // The atom at 0 (mass 0.5) is in P(Y ≥ 0) but not in P(Y > 0).
    assert!(near(f.sf_left(0.0) - f.sf(0.0), 0.5));
}

/// `x` stepped `n` ulps up (`up`) or down.
fn ulps(x: f64, n: u32, up: bool) -> f64 {
    (0..n).fold(x, |v, _| if up { v.next_up() } else { v.next_down() })
}

/// `(u − q_K)/β′` for the row's upper tail, or `None` if the tail is undefined.
fn upper_scale(levels: &[f64], vs: &[f64], u: f64) -> Option<f64> {
    let k = vs.len();
    if k < 2 {
        return None;
    }
    let (ta, tb) = (1.0 - levels[k - 2], 1.0 - levels[k - 1]);
    let beta = (vs[k - 1] - vs[k - 2]) / (tb / ta).ln();
    (beta.is_finite() && beta > 0.0).then(|| (u - vs[k - 1]) / beta)
}

/// Rows with strictly increasing quantiles (so the upper tail is defined) and an unbounded
/// upper side: support `[0, inf)` or `(-inf, inf)`.
fn tailed_row() -> impl Strategy<Value = (Vec<f64>, Vec<f64>, f64)> {
    (
        // A low top level leaves a heavy tail, where `1 − tail` rounds hardest.
        prop_oneof![Just(30u32), Just(100u32)]
            .prop_flat_map(|cap| prop::collection::btree_set(1u32..cap, 2..=9)),
        prop::collection::vec(1u32..=40, 9),
        1u32..=60,
        0u32..4,
        prop::bool::ANY,
    )
        .prop_map(|(lv, steps, base, scale, open_below)| {
            let levels: Vec<f64> = lv.iter().map(|&i| i as f64 / 100.0).collect();
            let sc = [0.37, 1.0, 3.1, 17.0][scale as usize];
            let mut q = base as f64 * sc;
            let vs = (0..levels.len())
                .map(|i| {
                    q += steps[i] as f64 * sc;
                    q
                })
                .collect();
            (levels, vs, if open_below { -INF } else { 0.0 })
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn interval_mass_nonnegative_across_q_k(
        (levels, vs, lo) in tailed_row(),
        down in prop_oneof![0u32..6, 0u32..3000],
        up in prop_oneof![1u32..4, 1u32..3000],
    ) {
        let k = vs.len();
        let q_k = vs[k - 1];
        let (l, u) = (ulps(q_k, down, false), ulps(q_k, up, true));
        prop_assume!(u > q_k);
        let b = buf(&levels, &vs, lo, INF);
        let f = b.view().row(0);
        let m = f.interval_mass(l, u);
        prop_assert!((0.0..=1.0).contains(&m), "mass {m} on [{l}, {u}]");
        // Strictly positive wherever the tail's own mass is a normal f64.
        if let Some(x) = upper_scale(&levels, &vs, u)
            && x.is_normal()
            && (levels[k - 1].next_up() < 1.0)
        {
            let tail = (1.0 - levels[k - 1]) * x;
            prop_assume!(tail.is_normal());
            prop_assert!(m > 0.0, "mass {m} on [{l}, {u}], q_K {q_k}");
            let one = Intervals { lo: &[l], hi: &[u] };
            let ls = log_score(&b.view(), &one).unwrap();
            prop_assert!(!ls.zero_mass[0], "zero_mass on [{l}, {u}]");
        }
    }
}
