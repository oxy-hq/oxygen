//! Cross-cutting sweeps: empty batches, determinism, and no NaN out.

use oxy_airdynamic::attribute::attribute;
use oxy_airdynamic::batch::{
    ActionBatch, DecisionBatch, DetectionBatch, EventBatch, ObservationBatch, PredictionBatch,
    RunStamp, ScoreBatch, StateBatch,
};
use oxy_airdynamic::checks::{decision_mutations, leak_issues, settlement_issues};
use oxy_airdynamic::cusum::{
    Calibrate, CusumParams, CusumState, DetectorRows, cusum, cusum_h_calibrate, cusum_h_for_arl0,
};
use oxy_airdynamic::dist::{Dists, Intervals, Support, exceed_prob, quantile_at};
use oxy_airdynamic::error::KernelError;
use oxy_airdynamic::group::{GroupRows, group_residual};
use oxy_airdynamic::lag1::{Lag1State, benjamini_hochberg, lag1_test, lag1_update};
use oxy_airdynamic::reference::{RefKind, concentration, entity_coverage, reference_dists};
use oxy_airdynamic::score::CoverageOut;
use oxy_airdynamic::score::{brier, coverage, interval_residual, log_score, pinball, pit};
use oxy_airdynamic::support::{SupportParams, support_check, support_fit, support_overlap};
use oxy_airdynamic::validate::validate;
use oxy_airdynamic_wire::codes::WorldKind;
use oxy_airdynamic_wire::hash::splitmix64;
use proptest::prelude::*;

const REAL: Support = Support {
    lo: f64::NEG_INFINITY,
    hi: f64::INFINITY,
};
const LEVELS: [f64; 3] = [0.1, 0.5, 0.9];

fn bits(v: &[f64]) -> Vec<u64> {
    v.iter().map(|x| x.to_bits()).collect()
}

#[test]
fn empty_batches_everywhere() {
    let d = Dists {
        levels: &LEVELS,
        values: &[],
        support: REAL,
    };
    let obs = Intervals { lo: &[], hi: &[] };

    assert_eq!(d.n().unwrap(), 0);
    assert!(validate(&d, None).unwrap().is_empty());
    assert!(validate(&d, Some(&obs)).unwrap().is_empty());
    // R7: quantile_at refuses probs outside (0, 1), so n = 0 uses an empty probs slice.
    assert!(quantile_at(&d, &[]).unwrap().is_empty());
    assert!(exceed_prob(&d, &[]).unwrap().is_empty());

    assert!(interval_residual(&[], &obs).unwrap().is_empty());
    let p = pit(&d, &obs, &[]).unwrap();
    assert!(p.u.is_empty() && p.z.is_empty() && p.informative.is_empty());
    let c = coverage(&d, &obs, &[0.5, 0.9]).unwrap();
    assert!(c.credit.is_empty() && c.state.is_empty());
    assert!(pinball(&d, &obs).unwrap().is_empty());
    let l = log_score(&d, &obs).unwrap();
    assert!(l.value.is_empty() && l.zero_mass.is_empty());
    assert!(brier(&[], &[]).unwrap().is_empty());

    let (buf, ok) = reference_dists(RefKind::Zero, &[], &LEVELS, REAL).unwrap();
    assert!(buf.values.is_empty() && ok.is_empty());
    let (buf, ok) = reference_dists(RefKind::SeasonalNaive, &[], &LEVELS, REAL).unwrap();
    assert!(buf.values.is_empty() && ok.is_empty());
    let cov = entity_coverage(&[], &[]).unwrap();
    assert_eq!((cov.entity_share, cov.unit_share), (1.0, 1.0));
    let con = concentration(&[], &[]).unwrap();
    assert_eq!(
        (con.top_idx, con.top_share, con.new_share),
        (None, 0.0, 0.0)
    );

    let cp = CusumParams {
        k: 0.5,
        h: 4.0,
        close_after: 3,
    };
    let rows = DetectorRows {
        key_idx: &[],
        t: &[],
        z: &[],
    };
    assert!(cusum(&cp, &mut [], &rows).unwrap().is_empty());
    let mut states = vec![CusumState::default()];
    assert!(cusum(&cp, &mut states, &rows).unwrap().is_empty());
    assert_eq!(states[0], CusumState::default());
    let mut l1 = [Lag1State::default()];
    lag1_update(&mut l1, &rows, 1).unwrap();
    assert_eq!(l1[0], Lag1State::default());
    assert!(lag1_test(&[]).is_empty());
    assert!(benjamini_hochberg(&[], 0.1).is_empty());
    assert!(cusum_h_for_arl0(0.5, 100.0).is_ok());
    // A calibration needs a sample (>= 200 points), so an empty one is a Param error.
    let cal = Calibrate {
        z_sample: &[],
        k: 0.5,
        arl0: 100.0,
        seed: 1,
    };
    assert!(matches!(
        cusum_h_calibrate(&cal),
        Err(KernelError::Param(_))
    ));

    let g = group_residual(
        &GroupRows {
            group_idx: &[],
            t: &[],
            z: &[],
        },
        2,
    )
    .unwrap();
    assert!(g.z_tilde.is_empty() && g.group_z.is_empty());

    let sp = SupportParams {
        bins: 4,
        tail: 0.01,
        n_min: 1,
    };
    // R18: fitting needs data, so an empty history is a Param error by design.
    let empty: &[f64] = &[];
    assert!(matches!(
        support_fit(&[empty], &sp),
        Err(KernelError::Param(_))
    ));
    let hist: Vec<f64> = (0..50).map(f64::from).collect();
    let summary = support_fit(&[&hist], &sp).unwrap();
    assert!(support_check(&summary, &[empty], &sp).unwrap().is_empty());
    let ov = support_overlap(&summary, &[empty], &sp).unwrap();
    assert_eq!((ov.any_out, ov.dist_p50, ov.dist_p95), (0.0, 0.0, 0.0));

    assert!(attribute(&[], 0.5, &[]).unwrap().is_empty());
    assert!(leak_issues(&[], &[]).unwrap().is_empty());
    assert!(settlement_issues(&[], &[], 0).unwrap().is_empty());
    let m = decision_mutations(&[], &[], &[]).unwrap();
    assert!(m.first_seen.is_empty() && m.mutated.is_empty());

    let (dv, _) = reference_dists(RefKind::Zero, &[], &LEVELS, REAL).unwrap();
    assert_eq!(dv.view().n().unwrap(), 0);
    empty_batch_types();
    // Scalar functions (norm_cdf, norm_ppf, the Cdf methods, is_backfill) take no batch and
    // are exempt.
}

fn empty_batch_types() {
    let ob = ObservationBatch {
        series: vec![],
        target: vec![],
        t: vec![],
        lo: vec![],
        hi: vec![],
        kind: vec![],
        obs_version: vec![],
    };
    assert!(ob.is_empty());
    ob.check_shape().unwrap();
    let st = StateBatch {
        series: vec![],
        t: vec![],
        feature: vec![],
        value: vec![],
        available_at: vec![],
    };
    assert!(st.is_empty());
    st.check_shape().unwrap();
    let ev = EventBatch {
        event: vec![],
        series: vec![],
        t: vec![],
        threshold: vec![],
        lost_lo: vec![],
        lost_hi: vec![],
    };
    assert!(ev.is_empty());
    ev.check_shape().unwrap();
    let de = DecisionBatch {
        series: vec![],
        t: vec![],
        action: vec![],
        recommended: vec![],
        taken: vec![],
        propensity: vec![],
        arm: vec![],
        policy_version: vec![],
        recorded_at: vec![],
        first_seen: vec![],
        mutated: vec![],
    };
    assert!(de.is_empty());
    de.check_shape().unwrap();
    let pr = PredictionBatch {
        id: vec![],
        series: vec![],
        t: vec![],
        issued_at: vec![],
        horizon: vec![],
        producer: vec![],
        levels: LEVELS.to_vec(),
        q: vec![],
        point: vec![],
        epistemic_sd: vec![],
        prob: vec![],
        backfill: vec![],
        support_violation: vec![],
    };
    assert!(pr.is_empty());
    pr.check_shape().unwrap();
    let sc = ScoreBatch {
        prediction: vec![],
        obs_version: vec![],
        obs_observed_at: vec![],
        series: vec![],
        group: vec![],
        target: vec![],
        producer: vec![],
        horizon: vec![],
        issued_at: vec![],
        backfill: vec![],
        settled: vec![],
        t: vec![],
        residual: vec![],
        has_dist: vec![],
        z: vec![],
        informative: vec![],
        log_score: vec![],
        cover: CoverageOut {
            credit: vec![],
            state: vec![],
        },
        support_violation: vec![],
        stamp: RunStamp {
            revision: String::new(),
            module_build: String::new(),
            kernel: "",
            world_kind: WorldKind::Real,
        },
    };
    assert!(sc.is_empty());
    sc.check_shape().unwrap();
    let dt = DetectionBatch {
        hits: vec![],
        cusum: vec![],
        lag1: vec![],
        watermark: 0,
    };
    assert!(dt.is_empty());
    dt.check_shape().unwrap();
    let ac = ActionBatch {
        verdicts: vec![],
        effects: vec![],
        trust: vec![],
    };
    assert!(ac.is_empty());
    ac.check_shape().unwrap();
}

/// Fixed-seed generator: the wire crate's `splitmix64` over a counter.
fn next(state: &mut u64) -> u64 {
    let out = splitmix64(*state);
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    out
}

fn unit(state: &mut u64) -> f64 {
    (next(state) >> 11) as f64 / (1u64 << 53) as f64
}

fn scoring_run() -> Vec<u64> {
    let n = 2000;
    let mut s = 42u64;
    let mut values = Vec::with_capacity(n * 3);
    let (mut lo, mut hi, mut seeds) = (vec![], vec![], vec![]);
    for _ in 0..n {
        let c = unit(&mut s) * 100.0;
        values.extend([c - 5.0, c, c + 5.0 + unit(&mut s)]);
        let y = c + (unit(&mut s) - 0.5) * 20.0;
        lo.push(y);
        hi.push(if unit(&mut s) < 0.3 { y + 2.0 } else { y });
        seeds.push(next(&mut s));
    }
    let d = Dists {
        levels: &LEVELS,
        values: &values,
        support: REAL,
    };
    let obs = Intervals { lo: &lo, hi: &hi };
    let p = pit(&d, &obs, &seeds).unwrap();
    let c = coverage(&d, &obs, &[0.5, 0.8]).unwrap();
    let l = log_score(&d, &obs).unwrap();
    let mut out = bits(&p.u);
    out.extend(bits(&p.z));
    out.extend(bits(&c.credit));
    out.extend(c.state.iter().map(|&x| x as u64));
    out.extend(bits(&l.value));
    out
}

fn cusum_run() -> (Vec<u64>, Vec<u64>) {
    let mut s = 7u64;
    let z: Vec<f64> = (0..400)
        .map(|i| {
            let shift = if i > 200 { 1.5 } else { 0.0 };
            (unit(&mut s) - 0.5) * 3.0 + shift
        })
        .collect();
    let t: Vec<i64> = (0..400).collect();
    let key = vec![0u32; 400];
    let rows = DetectorRows {
        key_idx: &key,
        t: &t,
        z: &z,
    };
    let p = CusumParams {
        k: 0.5,
        h: 5.0,
        close_after: 5,
    };
    let mut st = vec![CusumState::default()];
    let hits = cusum(&p, &mut st, &rows).unwrap();
    let h: Vec<u64> = hits
        .iter()
        .flat_map(|h| [h.t as u64, h.stat.to_bits(), h.dir as u64, h.kind as u64])
        .collect();
    (h, bits(&[st[0].s_pos, st[0].s_neg]))
}

fn support_run() -> Vec<u64> {
    let mut s = 99u64;
    let hist: Vec<f64> = (0..500).map(|_| unit(&mut s) * 10.0).collect();
    let hist2: Vec<f64> = (0..500).map(|_| unit(&mut s)).collect();
    let tgt: Vec<f64> = (0..200).map(|_| unit(&mut s) * 14.0 - 2.0).collect();
    let tgt2: Vec<f64> = (0..200).map(|_| unit(&mut s) * 1.5).collect();
    let p = SupportParams {
        bins: 10,
        tail: 0.01,
        n_min: 10,
    };
    let sum = support_fit(&[&hist, &hist2], &p).unwrap();
    let ov = support_overlap(&sum, &[&tgt, &tgt2], &p).unwrap();
    let mut out = bits(&sum.bin_lo);
    out.extend(bits(&sum.bin_hi));
    out.extend(sum.count.iter().copied());
    out.extend(bits(&sum.range_lo));
    out.extend(bits(&sum.range_hi));
    out.extend(bits(&ov.out_share));
    out.extend(bits(&[ov.any_out, ov.dist_p50, ov.dist_p95]));
    out
}

#[test]
fn determinism() {
    assert_eq!(scoring_run(), scoring_run());
    assert_eq!(cusum_run(), cusum_run());
    assert_eq!(support_run(), support_run());
}

#[derive(Debug, Clone)]
struct Case {
    support: Support,
    levels: Vec<f64>,
    values: Vec<f64>,
    lo: Vec<f64>,
    hi: Vec<f64>,
}

/// Quantile values and observation bounds are small integers (halves), so ties (atoms)
/// are common; supports are finite, `[0, inf)` and the whole line.
fn case() -> impl Strategy<Value = Case> {
    (
        0usize..3,
        prop::collection::btree_set(1u32..1000, 1..5),
        1usize..5,
    )
        .prop_flat_map(|(kind, lv, n)| {
            let levels: Vec<f64> = lv.into_iter().map(|x| f64::from(x) / 1000.0).collect();
            let k = levels.len();
            let (support, base, span) = match kind {
                0 => (Support { lo: 0.0, hi: 20.0 }, 0i32, 20i32),
                1 => (
                    Support {
                        lo: 0.0,
                        hi: f64::INFINITY,
                    },
                    0,
                    20,
                ),
                _ => (REAL, -10, 20),
            };
            let row = prop::collection::vec(0..=span, k);
            let obs = (0..=span, 0..=3i32, 0..5u8);
            (
                Just((support, levels)),
                prop::collection::vec(row, n),
                prop::collection::vec(obs, n),
                Just(base),
            )
        })
        .prop_map(|((support, levels), rows, obs, base)| {
            let mut values = vec![];
            for mut r in rows {
                r.sort_unstable();
                values.extend(r.into_iter().map(|v| f64::from(base + v)));
            }
            let (mut lo, mut hi) = (vec![], vec![]);
            for (p, w, mode) in obs {
                let a = f64::from(base + p);
                let b = (a + f64::from(w)).min(if support.hi.is_finite() {
                    support.hi
                } else {
                    a + 3.0
                });
                match mode {
                    0 => {
                        lo.push(a);
                        hi.push(a);
                    }
                    1 => {
                        lo.push(a);
                        hi.push(b);
                    }
                    2 => {
                        lo.push(a);
                        hi.push(support.hi);
                    }
                    3 => {
                        lo.push(support.lo.max(a - 2.0));
                        hi.push(b);
                    }
                    _ => {
                        // -inf lower bound where the support allows it, else the bound.
                        lo.push(support.lo);
                        hi.push(b);
                    }
                }
            }
            Case {
                support,
                levels,
                values,
                lo,
                hi,
            }
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]
    #[test]
    fn no_nan_out(c in case()) {
        let d = Dists { levels: &c.levels, values: &c.values, support: c.support };
        let obs = Intervals { lo: &c.lo, hi: &c.hi };
        prop_assume!(validate(&d, Some(&obs)).unwrap().is_empty());
        let n = d.n().unwrap();

        let seeds: Vec<u64> = (0..n as u64).map(|i| i.wrapping_mul(0x9E37_79B9)).collect();
        let p = pit(&d, &obs, &seeds).unwrap();
        prop_assert!(p.u.iter().chain(&p.z).all(|x| !x.is_nan()));

        let cv = coverage(&d, &obs, &[0.5, 0.9]).unwrap();
        prop_assert!(cv.credit.iter().all(|x| !x.is_nan()));

        let pb = pinball(&d, &obs).unwrap();
        prop_assert!(pb.iter().all(|x| !x.is_nan()));

        let ls = log_score(&d, &obs).unwrap();
        for (v, z) in ls.value.iter().zip(&ls.zero_mass) {
            prop_assert!(!v.is_nan());
            prop_assert_eq!(*z, *v == f64::NEG_INFINITY);
        }
    }
}

/// Score one row of `levels`/`values` on `support` against `[lo, hi]`.
fn one(
    support: Support,
    levels: &[f64],
    values: &[f64],
    lo: f64,
    hi: f64,
) -> (oxy_airdynamic::score::LogScoreOut, Vec<f64>, Vec<f64>) {
    let d = Dists {
        levels,
        values,
        support,
    };
    let obs = Intervals {
        lo: &[lo],
        hi: &[hi],
    };
    let p = pit(&d, &obs, &[1]).unwrap();
    let c = coverage(&d, &obs, &[0.5]).unwrap();
    let pb = pinball(&d, &obs).unwrap();
    assert!(
        p.u.iter()
            .chain(&p.z)
            .chain(&c.credit)
            .chain(&pb)
            .all(|x| !x.is_nan())
    );
    (log_score(&d, &obs).unwrap(), p.u, c.credit)
}

#[test]
fn no_nan_witnesses() {
    // Atom: K = 1, so the upper tail is an atom at q; an exact y above it has zero mass.
    let (l, u, _) = one(REAL, &[0.5], &[0.0], 5.0, 5.0);
    assert_eq!(l.value[0], f64::NEG_INFINITY);
    assert!(l.zero_mass[0]);
    assert!(u[0].is_finite());
    // Tied quantiles: y at the atom value has positive mass, so a finite score.
    let (l, _, _) = one(REAL, &[0.2, 0.5, 0.8], &[1.0, 1.0, 3.0], 1.0, 1.0);
    assert!(l.value[0].is_finite() && !l.zero_mass[0]);
    // Infinite upper bound.
    let (l, _, c) = one(REAL, &[0.2, 0.5, 0.8], &[1.0, 2.0, 3.0], 2.0, f64::INFINITY);
    assert!(l.value[0].is_finite() && !l.zero_mass[0]);
    assert!(c[0].is_finite());
    // Infinite lower bound on the whole line.
    let (l, _, c) = one(
        REAL,
        &[0.2, 0.5, 0.8],
        &[1.0, 2.0, 3.0],
        f64::NEG_INFINITY,
        2.0,
    );
    assert!(l.value[0].is_finite() && !l.zero_mass[0]);
    assert!(c[0].is_finite());
}

/// I1: every scoring kernel refuses a bad distribution row with `InvalidRow` naming it, rather
/// than scoring it (a NaN quantile used to give pinball 0 and a NaN PIT).
#[test]
fn bad_dist_rows_are_refused_by_every_kernel() {
    let bad_rows: [[f64; 3]; 3] = [
        [1.0, f64::NAN, 3.0],      // NaN quantile
        [3.0, 2.0, 1.0],           // non-monotone
        [1.0, 2.0, f64::INFINITY], // outside the support
    ];
    for bad in bad_rows {
        let mut values = vec![0.0, 1.0, 2.0];
        values.extend(bad);
        let d = Dists {
            levels: &LEVELS,
            values: &values,
            support: REAL,
        };
        let obs = Intervals {
            lo: &[1.0, 1.0],
            hi: &[1.0, 2.0],
        };
        let row1 = |r: Result<(), KernelError>, what: &str| {
            assert!(
                matches!(r, Err(KernelError::InvalidRow { row: 1, .. })),
                "{what} on {bad:?}: {r:?}"
            );
        };
        row1(pit(&d, &obs, &[1, 2]).map(drop), "pit");
        row1(coverage(&d, &obs, &[0.5]).map(drop), "coverage");
        row1(pinball(&d, &obs).map(drop), "pinball");
        row1(log_score(&d, &obs).map(drop), "log_score");
        row1(quantile_at(&d, &[0.5]).map(drop), "quantile_at");
        row1(exceed_prob(&d, &[1.0, 1.0]).map(drop), "exceed_prob");
    }
    let obs = Intervals {
        lo: &[1.0, 1.0],
        hi: &[1.0, 2.0],
    };
    let r = interval_residual(&[1.0, f64::NAN], &obs);
    assert!(
        matches!(r, Err(KernelError::InvalidRow { row: 1, .. })),
        "interval_residual: {r:?}"
    );
}
