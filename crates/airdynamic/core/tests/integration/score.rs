use oxy_airdynamic::dist::{Dists, DistsBuf, Intervals, Support};
use oxy_airdynamic::error::KernelError;
use oxy_airdynamic::score::{
    brier, coverage, interval_residual, log_score, pinball, pit, wilson_interval,
};
use oxy_airdynamic_wire::codes::CoverState;
use oxy_airdynamic_wire::hash::splitmix64;
use proptest::prelude::*;
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

const INF: f64 = f64::INFINITY;
const LEVELS: [f64; 3] = [0.1, 0.5, 0.9];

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
fn brier_known_values() {
    let b = brier(&[0.2, 0.9], &[false, true]).unwrap();
    assert!(
        (b[0] - 0.04).abs() < 1e-15 && (b[1] - 0.01).abs() < 1e-15,
        "{b:?}"
    );
}

#[test]
fn brier_rejects_bad_input() {
    assert!(matches!(
        brier(&[0.2, 1.5], &[false, true]),
        Err(KernelError::InvalidRow { row: 1, .. })
    ));
    assert!(matches!(
        brier(&[f64::NAN], &[true]),
        Err(KernelError::InvalidRow { row: 0, .. })
    ));
    assert!(matches!(
        brier(&[0.5], &[true, false]),
        Err(KernelError::Shape { .. })
    ));
}

#[test]
fn residual_cases_and_errors() {
    let obs = Intervals {
        lo: &[5.0, 5.0, 5.0],
        hi: &[8.0, 8.0, INF],
    };
    let r = interval_residual(&[6.0, 2.0, 9.0], &obs).unwrap();
    assert_eq!(r, vec![0.0, 3.0, 0.0]);
    let r = interval_residual(
        &[10.0],
        &Intervals {
            lo: &[5.0],
            hi: &[8.0],
        },
    )
    .unwrap();
    assert_eq!(r, vec![-2.0]);
    assert!(matches!(
        interval_residual(
            &[1.0, 2.0],
            &Intervals {
                lo: &[1.0],
                hi: &[1.0]
            }
        ),
        Err(KernelError::Shape { .. })
    ));
    assert!(matches!(
        interval_residual(
            &[1.0],
            &Intervals {
                lo: &[3.0],
                hi: &[2.0]
            }
        ),
        Err(KernelError::InvalidRow { row: 0, .. })
    ));
    assert!(matches!(
        interval_residual(
            &[1.0],
            &Intervals {
                lo: &[f64::NAN],
                hi: &[2.0]
            }
        ),
        Err(KernelError::InvalidRow { row: 0, .. })
    ));
}

#[test]
fn zero_mass_is_minus_infinity() {
    let b = buf(&LEVELS, &[10.0, 20.0, 40.0, 10.0, 20.0, 40.0], 0.0, 100.0);
    let d = b.view();
    // Entirely above the support, and entirely below it.
    let obs = Intervals {
        lo: &[150.0, -9.0],
        hi: &[160.0, -5.0],
    };
    let ls = log_score(&d, &obs).unwrap();
    assert_eq!(ls.value, vec![-INF, -INF]);
    assert_eq!(ls.zero_mass, vec![true, true]);
    let p = pit(&d, &obs, &[1, 2]).unwrap();
    for u in p.u {
        assert!((1e-6..=1.0 - 1e-6).contains(&u), "{u}");
    }
    assert!(p.z.iter().all(|z| z.is_finite()));
    // A positive-mass row is finite.
    let ok = log_score(
        &d,
        &Intervals {
            lo: &[15.0, 15.0],
            hi: &[30.0, 30.0],
        },
    )
    .unwrap();
    assert!(ok.value[0].is_finite() && !ok.zero_mass[0]);
}

#[test]
fn log_score_atom_and_interval() {
    // Quantiles tie at the lower bound: an atom of mass 0.1 at 0.
    let b = buf(&LEVELS, &[0.0, 20.0, 40.0, 0.0, 20.0, 40.0], 0.0, INF);
    let d = b.view();
    let obs = Intervals {
        lo: &[0.0, 10.0],
        hi: &[0.0, 20.0],
    };
    let ls = log_score(&d, &obs).unwrap();
    assert!(near(ls.value[0], 0.1f64.ln()), "{}", ls.value[0]);
    assert!(near(ls.value[1], (0.5f64 - d.row(0).cdf_left(10.0)).ln()));
}

#[test]
fn exact_observation_at_a_finite_ceiling_is_finite() {
    let b = buf(&LEVELS, &[2.0, 4.0, 10.0, 2.0, 4.0, 10.0], 0.0, 20.0);
    let d = b.view();
    let obs = Intervals {
        lo: &[20.0, 20.0],
        hi: &[20.0, 20.0],
    };
    let ls = log_score(&d, &obs).unwrap();
    assert!(near(ls.value[0], 0.01f64.ln()), "{}", ls.value[0]);
    assert_eq!(ls.zero_mass, vec![false, false]);
}

#[test]
fn coverage_layout_credit_and_state() {
    let b = buf(&LEVELS, &[10.0, 20.0, 40.0].repeat(3), 0.0, INF);
    let d = b.view();
    let obs = Intervals {
        lo: &[20.0, 0.0, 20.0],
        hi: &[20.0, 0.0, INF],
    };
    let c = coverage(&d, &obs, &[0.5, 0.8]).unwrap();
    assert_eq!(c.credit.len(), 6);
    assert_eq!(c.state.len(), 6);
    // Row 0 exact at the median: inside both bands.
    assert_eq!(c.credit[0], 1.0);
    assert_eq!(c.credit[1], 1.0);
    assert_eq!(c.state[0], CoverState::In);
    // Row 1 exact at 0: F(0)=0 is outside both bands.
    assert_eq!(c.credit[2], 0.0);
    assert_eq!(c.state[2], CoverState::Out);
    // Row 2 [20, inf): F in [0.5, 1]; band 0.5 = [0.25, 0.75] overlaps 0.25 of width 0.5.
    assert!(near(c.credit[4], 0.5), "{}", c.credit[4]);
    assert_eq!(c.state[4], CoverState::Indet);
}

#[test]
fn coverage_on_the_straddle_row() {
    // Quantiles 10, 20, 40 at 0.1, 0.5, 0.9 on [0, inf): the upper tail has mass 0.1 and decay
    // length beta = 20 / ln 5. An observation [q_K, q_K + beta ln 2] holds 0.05 of it.
    let b = buf(&LEVELS, &[10.0, 20.0, 40.0], 0.0, INF);
    let d = b.view();
    let beta = 20.0 / 5f64.ln();
    let u = 40.0 + beta * 2f64.ln();
    let c = coverage(
        &d,
        &Intervals {
            lo: &[40.0],
            hi: &[u],
        },
        &[0.85],
    )
    .unwrap();
    // F runs 0.9 to 0.95; the 0.85 band tops out at 0.925: half the width, not the point rule.
    assert!((c.credit[0] - 0.5).abs() < 1e-9, "{}", c.credit[0]);
    // A one-ulp-either-side straddle of q_K: a credit in [0, 1], never NaN or negative.
    let (l, u) = (40f64.next_down(), 40f64.next_up());
    let obs = Intervals { lo: &[l], hi: &[u] };
    let c = coverage(&d, &obs, &[0.5, 0.8, 0.85, 0.9]).unwrap();
    for x in c.credit {
        assert!((0.0..=1.0).contains(&x), "{x}");
    }
    let ls = log_score(&d, &obs).unwrap();
    assert!(!ls.zero_mass[0], "{ls:?}");
}

#[test]
fn coverage_rejects_bad_levels() {
    let b = buf(&LEVELS, &[10.0, 20.0, 40.0], 0.0, INF);
    let obs = Intervals {
        lo: &[1.0],
        hi: &[1.0],
    };
    for bad in [0.0, 1.0, -0.2, 1.5, f64::NAN] {
        assert!(matches!(
            coverage(&b.view(), &obs, &[bad]),
            Err(KernelError::Param(_))
        ));
    }
}

#[test]
fn shape_mismatches() {
    let b = buf(&LEVELS, &[10.0, 20.0, 40.0], 0.0, INF);
    let obs = Intervals {
        lo: &[1.0, 2.0],
        hi: &[1.0, 2.0],
    };
    assert!(matches!(
        pinball(&b.view(), &obs),
        Err(KernelError::Shape { .. })
    ));
    assert!(matches!(
        log_score(&b.view(), &obs),
        Err(KernelError::Shape { .. })
    ));
    let one = Intervals {
        lo: &[1.0],
        hi: &[1.0],
    };
    assert!(matches!(
        pit(&b.view(), &one, &[1, 2]),
        Err(KernelError::Shape { .. })
    ));
}

/// A valid row on `[0, ∞)` (or the whole line): strictly increasing quantiles.
fn row_strategy() -> impl Strategy<Value = (bool, Vec<f64>)> {
    (
        any::<bool>(),
        -50.0..50.0f64,
        proptest::collection::vec(0.5..20.0f64, 3),
    )
        .prop_map(|(bounded, start, steps)| {
            let mut acc = if bounded { 0.5 } else { start };
            let vals = steps
                .iter()
                .map(|s| {
                    acc += s;
                    acc
                })
                .collect();
            (bounded, vals)
        })
}

fn support_for(bounded: bool) -> Support {
    Support {
        lo: if bounded { 0.0 } else { -INF },
        hi: INF,
    }
}

proptest! {
    #[test]
    fn exact_reduction((bounded, vals) in row_strategy(), y in -20.0..120.0f64) {
        let b = DistsBuf { levels: LEVELS.to_vec(), values: vals.clone(), support: support_for(bounded) };
        let d = b.view();
        let f = d.row(0);
        let obs = Intervals { lo: &[y], hi: &[y] };

        let q = oxy_airdynamic::dist::quantile_at(&d, &[0.5]).unwrap()[0];
        let r = interval_residual(&[q], &obs).unwrap();
        prop_assert_eq!(r[0], y - q);

        let p = pit(&d, &obs, &[12345]).unwrap();
        prop_assert!(near(p.u[0], f.cdf(y).clamp(1e-6, 1.0 - 1e-6)));

        let c = coverage(&d, &obs, &[0.5, 0.8]).unwrap();
        prop_assert!(c.state.iter().all(|s| *s != CoverState::Indet));

        let pb = pinball(&d, &obs).unwrap();
        for (k, &tau) in LEVELS.iter().enumerate() {
            let qk = vals[k];
            let textbook = (y - qk) * (tau - if y < qk { 1.0 } else { 0.0 });
            prop_assert!(near(pb[k], textbook), "{} vs {}", pb[k], textbook);
        }

        let ls = log_score(&d, &obs).unwrap();
        let dens = f.density(y);
        if dens > 0.0 {
            prop_assert!(near(ls.value[0], dens.ln()));
            prop_assert!(!ls.zero_mass[0]);
        } else {
            prop_assert_eq!(ls.value[0], -INF);
            prop_assert!(ls.zero_mass[0]);
        }
    }

    #[test]
    fn widening_never_hurts(
        (bounded, vals) in row_strategy(),
        l in -20.0..100.0f64,
        w in 0.0..30.0f64,
        a in 0.0..20.0f64,
        c in 0.0..20.0f64,
        pt in -20.0..120.0f64,
    ) {
        let b = DistsBuf { levels: LEVELS.to_vec(), values: vals, support: support_for(bounded) };
        let d = b.view();
        let (nl, nu) = (l, l + w);
        let (wl, wu) = (l - a, l + w + c);
        let narrow = Intervals { lo: &[nl], hi: &[nu] };
        let wide = Intervals { lo: &[wl], hi: &[wu] };
        let rn = interval_residual(&[pt], &narrow).unwrap()[0].abs();
        let rw = interval_residual(&[pt], &wide).unwrap()[0].abs();
        prop_assert!(rw <= rn);

        let p = pit(&d, &wide, &[99]).unwrap();
        let f = d.row(0);
        let lo = f.cdf_left(wl).clamp(1e-6, 1.0 - 1e-6);
        let hi = f.cdf(wu).clamp(1e-6, 1.0 - 1e-6);
        prop_assert!(p.u[0] >= lo - 1e-12 && p.u[0] <= hi + 1e-12);
    }
}

// ---- calibration under censoring ----

const GRID: [f64; 9] = [0.05, 0.10, 0.15, 0.25, 0.5, 0.75, 0.85, 0.90, 0.95];

/// Gamma(2, 10) quantile by bisection on `1 − e^{−x/10}(1 + x/10)`.
fn gamma_q(p: f64) -> f64 {
    let cdf = |x: f64| 1.0 - (-x / 10.0).exp() * (1.0 + x / 10.0);
    let (mut lo, mut hi) = (0.0, 1000.0);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if cdf(mid) < p { lo = mid } else { hi = mid }
    }
    0.5 * (lo + hi)
}

fn ks(mut u: Vec<f64>) -> f64 {
    u.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = u.len() as f64;
    u.iter().enumerate().fold(0.0, |m, (i, &x)| {
        let hi = ((i + 1) as f64 / n - x).abs();
        let lo = (x - i as f64 / n).abs();
        f64::max(m, hi.max(lo))
    })
}

struct Sim {
    d: DistsBuf,
    y: Vec<f64>,
    s: Vec<f64>,
}

fn simulate(n: usize) -> Sim {
    let row: Vec<f64> = GRID.iter().map(|&p| gamma_q(p)).collect();
    let one = DistsBuf {
        levels: GRID.to_vec(),
        values: row.clone(),
        support: Support { lo: 0.0, hi: INF },
    };
    let f = one.view().row(0);
    let mut rng = StdRng::seed_from_u64(7);
    let (mut y, mut s) = (Vec::with_capacity(n), Vec::with_capacity(n));
    for _ in 0..n {
        let (u1, u2): (f64, f64) = (rng.random(), rng.random());
        y.push(f.quantile(u1));
        s.push(f.quantile(u2));
    }
    let values = row.iter().copied().cycle().take(n * GRID.len()).collect();
    Sim {
        d: DistsBuf { values, ..one },
        y,
        s,
    }
}

fn seeds(n: usize) -> Vec<u64> {
    (0..n as u64).map(splitmix64).collect()
}

#[test]
fn calibration_under_censoring() {
    let n = 20_000;
    let sim = simulate(n);
    let (mut lo, mut hi) = (Vec::new(), Vec::new());
    for (&y, &s) in sim.y.iter().zip(&sim.s) {
        if y < s {
            {
                lo.push(y);
                hi.push(y);
            }
        } else {
            {
                lo.push(s);
                hi.push(INF);
            }
        }
    }
    let obs = Intervals { lo: &lo, hi: &hi };
    let d: Dists = sim.d.view();
    let p = pit(&d, &obs, &seeds(n)).unwrap();
    let crit = 1.628 / (n as f64).sqrt();
    let stat = ks(p.u.clone());
    assert!(stat < crit, "KS {stat} >= {crit}");
    let c = coverage(&d, &obs, &[0.8]).unwrap();
    let mean = c.credit.iter().sum::<f64>() / n as f64;
    assert!((mean - 0.8).abs() < 0.01, "mean credit {mean}");
}

#[test]
fn censored_as_exact_fails() {
    let n = 20_000;
    let sim = simulate(n);
    let m: Vec<f64> = sim.y.iter().zip(&sim.s).map(|(&y, &s)| y.min(s)).collect();
    let obs = Intervals { lo: &m, hi: &m };
    let p = pit(&sim.d.view(), &obs, &seeds(n)).unwrap();
    let crit = 1.628 / (n as f64).sqrt();
    let stat = ks(p.u);
    assert!(stat > crit, "KS {stat} <= {crit}");
}

/// I2: 50 decay lengths past `q_K` the upper tail mass is ~1e-23, below f64's resolution
/// next to 1; the survival form keeps it, so neither observation is a false zero mass.
#[test]
fn far_upper_tail_keeps_its_mass() {
    let b = buf(&LEVELS, &[0.0, 10.0, 20.0].repeat(2), -INF, INF);
    let beta = 10.0 / (0.5f64 / 0.1).ln();
    let y = 20.0 + 50.0 * beta;
    let obs = Intervals {
        lo: &[y, y],
        hi: &[y, y + beta],
    };
    let ls = log_score(&b.view(), &obs).unwrap();
    for i in 0..2 {
        assert!(
            ls.value[i].is_finite() && !ls.zero_mass[i],
            "row {i}: {:?}",
            ls
        );
    }
    // The interval [y, y + β] holds 0.1·e⁻⁵⁰·(1 − e⁻¹).
    let want = (0.1f64).ln() - 50.0 + (1.0 - (-1.0f64).exp()).ln();
    assert!(
        (ls.value[1] - want).abs() < 1e-9,
        "{} vs {want}",
        ls.value[1]
    );
}

/// An exact `y` inside the support but past the top atom (tied upper quantiles leave no tail,
/// so F is flat at 1 from 4 to ∞) sits in a gap: zero mass, `−∞`, and a PIT inside the clip.
#[test]
fn exact_y_in_a_gap_is_zero_mass() {
    let b = buf(&LEVELS, &[2.0, 4.0, 4.0], 0.0, INF);
    let obs = Intervals {
        lo: &[6.0],
        hi: &[6.0],
    };
    let ls = log_score(&b.view(), &obs).unwrap();
    assert_eq!(ls.value, vec![-INF]);
    assert_eq!(ls.zero_mass, vec![true]);
    let p = pit(&b.view(), &obs, &[3]).unwrap();
    assert!((1e-6..=1.0 - 1e-6).contains(&p.u[0]));
}

/// `[+∞, +∞]` and `[−∞, −∞]` would give an infinite residual and pinball: refused.
#[test]
fn infinite_point_observations_are_refused() {
    let b = buf(&LEVELS, &[10.0, 20.0, 40.0].repeat(2), -INF, INF);
    for (l, u) in [(INF, INF), (-INF, -INF)] {
        let obs = Intervals {
            lo: &[1.0, l],
            hi: &[1.0, u],
        };
        assert!(matches!(
            pinball(&b.view(), &obs),
            Err(KernelError::InvalidRow { row: 1, .. })
        ));
        assert!(matches!(
            interval_residual(&[0.0, 0.0], &obs),
            Err(KernelError::InvalidRow { row: 1, .. })
        ));
    }
}

/// The 95% Wilson score interval: 8 of 10 is (0.4902, 0.9433) to four decimals, no trials is
/// the whole unit interval, and the bounds stay inside it at the edges.
#[test]
fn wilson_known_values() {
    let four = |v: f64| (v * 1e4).round() / 1e4;
    let (lo, hi) = wilson_interval(8, 10, 1.959964);
    assert_eq!((four(lo), four(hi)), (0.4902, 0.9433));
    assert_eq!(wilson_interval(0, 0, 1.959964), (0.0, 1.0));
    let (lo, hi) = wilson_interval(0, 5, 1.959964);
    assert!(lo.abs() < 1e-12, "{lo}");
    assert!(hi > 0.0 && hi < 1.0, "{hi}");
    let (lo, hi) = wilson_interval(5, 5, 1.959964);
    assert!(lo > 0.0 && lo < 1.0, "{lo}");
    assert!((hi - 1.0).abs() < 1e-12, "{hi}");
}
