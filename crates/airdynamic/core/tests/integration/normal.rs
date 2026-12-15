use oxy_airdynamic::normal::{norm_cdf, norm_ppf};
use proptest::prelude::*;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * b.abs()
}

#[test]
fn cdf_goldens() {
    for (x, want) in [
        (-8.0, 6.220960574271784e-16),
        (-1.96, 0.02499789514822043),
        (1.0, 0.8413447460685429),
        (5.0, 0.9999997133484281),
    ] {
        let got = norm_cdf(x);
        assert!(close(got, want), "norm_cdf({x}) = {got:e}, want {want:e}");
    }
    assert_eq!(norm_cdf(0.0), 0.5);
}

#[test]
fn ppf_goldens() {
    for (p, want) in [
        (1e-6, -4.753424308822899),
        (0.025, -1.9599639845400538),
        (0.975, 1.9599639845400534),
        (0.999999, 4.753424308817086),
    ] {
        let got = norm_ppf(p);
        assert!(close(got, want), "norm_ppf({p}) = {got}, want {want}");
    }
    assert!(norm_ppf(0.5).abs() <= 1e-15);
}

#[test]
fn ppf_out_of_range() {
    assert_eq!(norm_ppf(0.0), f64::NEG_INFINITY);
    assert_eq!(norm_ppf(-1.0), f64::NEG_INFINITY);
    assert_eq!(norm_ppf(1.0), f64::INFINITY);
    assert_eq!(norm_ppf(2.0), f64::INFINITY);
    assert!(norm_ppf(f64::NAN).is_nan());
}

proptest! {
    #[test]
    fn roundtrip(p in 1e-6f64..=(1.0 - 1e-6)) {
        let err = (norm_cdf(norm_ppf(p)) - p).abs();
        let bound = 1e-13 * p.min(1.0 - p) + 2e-16;
        prop_assert!(err <= bound, "p={p} err={err:e} bound={bound:e}");
    }

    #[test]
    fn cdf_monotone(a in -40.0f64..40.0, b in -40.0f64..40.0) {
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        prop_assert!(norm_cdf(lo) <= norm_cdf(hi));
    }
}

/// Inside Cody's first two ranges (|x| < 0.46875 and 0.46875 ≤ |x| ≤ 4); expected values from
/// Python's `0.5 * math.erfc(-x / math.sqrt(2))` (`python3 -I`), relative 1e-15.
#[test]
fn cdf_goldens_from_python_erfc() {
    for (x, want) in [(0.3, 0.6179114221889526), (-0.6, 0.27425311775007366)] {
        let got = norm_cdf(x);
        assert!(
            ((got - want) / want).abs() <= 1e-15,
            "norm_cdf({x}) = {got:e}, want {want:e}"
        );
    }
}

/// The far lower tail of AS241, checked by a round trip through the independent `erfc`.
#[test]
fn ppf_far_tail_round_trips() {
    let p = 1e-15;
    let x = norm_ppf(p);
    assert!(x.is_finite() && x < -7.9 && x > -8.0, "{x}");
    let back = norm_cdf(x);
    assert!(((back - p) / p).abs() <= 1e-12, "norm_cdf({x}) = {back:e}");
}

#[test]
fn cdf_at_nan_and_infinities() {
    assert!(norm_cdf(f64::NAN).is_nan());
    assert_eq!(norm_cdf(f64::INFINITY), 1.0);
    assert_eq!(norm_cdf(f64::NEG_INFINITY), 0.0);
}
