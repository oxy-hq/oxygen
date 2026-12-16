use oxy_airdynamic::error::KernelError;
use oxy_airdynamic::support::{
    PairSummary, SupportParams, SupportSummary, combine_violations, support_check, support_fit,
    support_overlap, support_pairs_check, support_pairs_fit,
};
use proptest::prelude::*;
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

fn sample(seed: u64, n: usize) -> Vec<f64> {
    let mut r = StdRng::seed_from_u64(seed);
    (0..n).map(|_| r.random::<f64>()).collect()
}

#[test]
fn support_in_range_and_sparse_bin() {
    let xs = sample(7, 2000);
    let p = SupportParams {
        bins: 20,
        tail: 0.005,
        n_min: 20,
    };
    let s = support_fit(&[&xs], &p).unwrap();
    // a value beyond the 99.5th percentile is flagged, a central one is not
    let mut sorted = xs.clone();
    sorted.sort_by(f64::total_cmp);
    let top = sorted[1998]; // ~99.9th percentile
    let out = support_check(&s, &[&[top, 0.5, -1.0]], &p).unwrap();
    assert_eq!(out, vec![1, 0, 1]);
    // a hand-built summary with a 3-row bin flags a value inside it
    let sparse = SupportSummary {
        feature: vec![0, 0],
        bin_lo: vec![0.0, 0.5],
        bin_hi: vec![0.5, 1.0],
        count: vec![3, 500],
        range_lo: vec![0.0],
        range_hi: vec![1.0],
    };
    let out = support_check(&sparse, &[&[0.25, 0.75]], &p).unwrap();
    assert_eq!(out, vec![1, 0]);
}

#[test]
fn support_second_feature_reported() {
    let a = sample(1, 1000);
    let b = sample(2, 1000);
    let p = SupportParams {
        bins: 10,
        tail: 0.005,
        n_min: 20,
    };
    let s = support_fit(&[&a, &b], &p).unwrap();
    let out = support_check(&s, &[&[0.5], &[9.0]], &p).unwrap();
    assert_eq!(out, vec![2]);
}

#[test]
fn support_refusals() {
    let p = SupportParams {
        bins: 0,
        tail: 0.005,
        n_min: 20,
    };
    assert!(matches!(
        support_fit(&[&[1.0, 2.0]], &p),
        Err(KernelError::Param(_))
    ));
    let p = SupportParams { bins: 4, ..p };
    assert!(matches!(
        support_fit(&[&[1.0, f64::NAN]], &p),
        Err(KernelError::InvalidRow { .. })
    ));
    assert!(matches!(
        support_fit(&[&[1.0, f64::INFINITY]], &p),
        Err(KernelError::InvalidRow {
            row: 1,
            reason: "non-finite feature"
        })
    ));
    assert!(matches!(
        support_fit(&[&[1.0, 2.0], &[1.0]], &p),
        Err(KernelError::Shape { .. })
    ));
}

#[test]
fn overlap_identical_is_zero() {
    let xs = sample(11, 2001);
    let p = SupportParams {
        bins: 20,
        tail: 0.005,
        n_min: 20,
    };
    let s = support_fit(&[&xs], &p).unwrap();
    let o = support_overlap(&s, &[&xs], &p).unwrap();
    assert!(o.any_out <= 0.01, "{}", o.any_out);
    assert_eq!(o.dist_p95, 0.0);
    assert_eq!(o.out_share.len(), 1);
}

#[test]
fn overlap_shifted_is_far() {
    let xs = sample(11, 2000);
    let shifted: Vec<f64> = xs.iter().map(|x| x + 2.0).collect();
    let p = SupportParams {
        bins: 20,
        tail: 0.005,
        n_min: 20,
    };
    let s = support_fit(&[&xs], &p).unwrap();
    let o = support_overlap(&s, &[&shifted], &p).unwrap();
    assert!(o.any_out > 0.99);
    assert!(o.out_share[0] > 0.99);
    assert!(o.dist_p50 > 0.9, "{}", o.dist_p50);
    let e = support_overlap(&s, &[&[]], &p).unwrap();
    assert_eq!((e.any_out, e.dist_p50, e.dist_p95), (0.0, 0.0, 0.0));
}

#[test]
fn overlap_refuses_infinite_and_constant_source_distance() {
    let p = SupportParams {
        bins: 4,
        tail: 0.0,
        n_min: 1,
    };
    let s = support_fit(&[&[3.0, 3.0, 3.0, 3.0]], &p).unwrap();
    let o = support_overlap(&s, &[&[8.0]], &p).unwrap();
    assert_eq!(o.dist_p50, 5.0);
    assert!(matches!(
        support_check(&s, &[&[f64::INFINITY]], &p),
        Err(KernelError::InvalidRow { .. })
    ));
    assert!(matches!(
        support_overlap(&s, &[&[f64::NEG_INFINITY]], &p),
        Err(KernelError::InvalidRow { .. })
    ));
}

/// I8: 399 rows at 20 bins leave some bins at 19 < n_min = 20, so an in-range row there was
/// flagged. The adaptive count (`floor(399 / 20) = 19` bins of ≥ 21 rows) flags none.
#[test]
fn adaptive_bins_do_not_flag_a_399_row_history() {
    let xs = sample(5, 399);
    let p = SupportParams {
        bins: 20,
        tail: 0.005,
        n_min: 20,
    };
    let s = support_fit(&[&xs], &p).unwrap();
    let mid: Vec<f64> = (1..20).map(|i| f64::from(i) / 20.0).collect();
    let out = support_check(&s, &[&mid], &p).unwrap();
    assert!(out.iter().all(|&v| v == 0), "{out:?}");
}

/// I8: fewer rows than `n_min` is one thin bin, so every target row is flagged.
#[test]
fn a_history_thinner_than_n_min_flags_every_row() {
    let xs = sample(6, 10);
    let p = SupportParams {
        bins: 20,
        tail: 0.005,
        n_min: 20,
    };
    let s = support_fit(&[&xs], &p).unwrap();
    let mut sorted = xs.clone();
    sorted.sort_by(f64::total_cmp);
    let out = support_check(&s, &[&sorted], &p).unwrap();
    assert!(out.iter().all(|&v| v == 1), "{out:?}");
}

/// I7: a hand-built summary whose columns disagree is `Shape`, never a panic.
#[test]
fn inconsistent_summaries_are_shape_errors() {
    let p = SupportParams {
        bins: 4,
        tail: 0.0,
        n_min: 1,
    };
    let good = SupportSummary {
        feature: vec![0, 0],
        bin_lo: vec![0.0, 0.5],
        bin_hi: vec![0.5, 1.0],
        count: vec![5, 5],
        range_lo: vec![0.0],
        range_hi: vec![1.0],
    };
    support_check(&good, &[&[0.2]], &p).unwrap();
    let broken: [fn(&mut SupportSummary); 6] = [
        |s| {
            s.bin_lo.pop();
        },
        |s| {
            s.bin_hi.pop();
        },
        |s| {
            s.count.pop();
        },
        |s| s.range_hi.push(2.0),
        |s| s.feature[1] = 1,
        |s| s.feature.push(0),
    ];
    for (i, f) in broken.iter().enumerate() {
        let mut s = good.clone();
        f(&mut s);
        assert!(
            matches!(
                support_check(&s, &[&[0.2]], &p),
                Err(KernelError::Shape { .. })
            ),
            "case {i}"
        );
        assert!(
            matches!(
                support_overlap(&s, &[&[0.2]], &p),
                Err(KernelError::Shape { .. })
            ),
            "case {i}"
        );
    }
}

/// I7: feature `f` is reported as `f + 1` in a `u16`, so 65,535 features are refused.
#[test]
fn too_many_features_is_param() {
    let p = SupportParams {
        bins: 1,
        tail: 0.0,
        n_min: 0,
    };
    let one: &[f64] = &[1.0];
    let cols = vec![one; usize::from(u16::MAX)];
    assert!(matches!(support_fit(&cols, &p), Err(KernelError::Param(_))));
    let s = support_fit(&cols[..1], &p).unwrap();
    assert!(matches!(
        support_check(&s, &cols, &p),
        Err(KernelError::Param(_))
    ));
    assert!(matches!(
        support_overlap(&s, &cols, &p),
        Err(KernelError::Param(_))
    ));
}

/// A summary whose `feature` column is not non-decreasing is `Shape`, in check and overlap.
#[test]
fn unsorted_feature_column_is_a_shape_error() {
    let p = SupportParams {
        bins: 4,
        tail: 0.0,
        n_min: 1,
    };
    let s = SupportSummary {
        feature: vec![1, 0],
        bin_lo: vec![0.0, 0.0],
        bin_hi: vec![1.0, 1.0],
        count: vec![5, 5],
        range_lo: vec![0.0, 0.0],
        range_hi: vec![1.0, 1.0],
    };
    let t: [&[f64]; 2] = [&[0.2], &[0.2]];
    assert!(matches!(
        support_check(&s, &t, &p),
        Err(KernelError::Shape { .. })
    ));
    assert!(matches!(
        support_overlap(&s, &t, &p),
        Err(KernelError::Shape { .. })
    ));
}

fn pp(bins: u16, n_min: u64) -> SupportParams {
    SupportParams {
        bins,
        tail: 0.005,
        n_min,
    }
}

fn line() -> (Vec<f64>, Vec<f64>) {
    let cond: Vec<f64> = (1..=100).map(f64::from).collect();
    let act = cond.iter().map(|c| 2.0 * c).collect();
    (act, cond)
}

#[test]
fn pair_known_values() {
    let (act, cond) = line();
    let s = support_pairs_fit(&[(&act, &cond)], &pp(4, 20)).unwrap();
    assert_eq!(s.bin_lo, vec![1.0, 26.0, 51.0, 76.0]);
    assert_eq!(s.bin_hi, vec![25.0, 50.0, 75.0, 100.0]);
    assert_eq!(s.seen_lo[1], 52.0);
    assert_eq!(s.seen_hi[1], 100.0);
    assert_eq!(
        support_pairs_check(&s, &[(&[300.0], &[50.0])]).unwrap(),
        vec![1]
    );
    assert_eq!(
        support_pairs_check(&s, &[(&[100.0], &[50.0])]).unwrap(),
        vec![0]
    );
}

#[test]
fn condition_past_the_ends_uses_end_bins() {
    let (act, cond) = line();
    let s = support_pairs_fit(&[(&act, &cond)], &pp(4, 20)).unwrap();
    // last bin seen 152..200; first bin seen 2..50
    let got = support_pairs_check(
        &s,
        &[(&[180.0, 1000.0, 10.0, -5.0], &[500.0, 500.0, -9.0, -9.0])],
    )
    .unwrap();
    assert_eq!(got, vec![0, 1, 0, 1]);
}

#[test]
fn first_violating_pair_wins_and_count_must_match() {
    let (act, cond) = line();
    let s = support_pairs_fit(&[(&act, &cond), (&act, &cond)], &pp(4, 20)).unwrap();
    let bad = [999.0];
    let ok = [100.0];
    let c = [50.0];
    assert_eq!(
        support_pairs_check(&s, &[(&ok, &c), (&bad, &c)]).unwrap(),
        vec![2]
    );
    assert!(matches!(
        support_pairs_check(&s, &[(&ok, &c)]),
        Err(KernelError::Shape { .. })
    ));
}

#[test]
fn encoding_is_pinned() {
    assert_eq!(
        combine_violations(&[0, 2, 0], &[1, 1, 0], 3).unwrap(),
        vec![4, 2, 0]
    );
    assert!(matches!(
        combine_violations(&[0], &[2], u16::MAX - 1),
        Err(KernelError::Param(_))
    ));
    assert!(matches!(
        combine_violations(&[0], &[], 1),
        Err(KernelError::Shape { .. })
    ));
}

#[test]
fn empty_history_is_param() {
    let e: [f64; 0] = [];
    assert!(matches!(
        support_pairs_fit(&[(&e, &e)], &pp(4, 20)),
        Err(KernelError::Param(_))
    ));
}

#[test]
fn empty_target_is_ok() {
    let (act, cond) = line();
    let s = support_pairs_fit(&[(&act, &cond)], &pp(4, 20)).unwrap();
    let e: [f64; 0] = [];
    assert_eq!(
        support_pairs_check(&s, &[(&e, &e)]).unwrap(),
        Vec::<u16>::new()
    );
}

#[test]
fn nan_is_invalid_row() {
    let p = pp(4, 1);
    assert!(matches!(
        support_pairs_fit(&[(&[1.0, f64::NAN], &[1.0, 2.0])], &p),
        Err(KernelError::InvalidRow { row: 1, .. })
    ));
    assert!(matches!(
        support_pairs_fit(&[(&[1.0, 2.0], &[f64::NAN, 2.0])], &p),
        Err(KernelError::InvalidRow { row: 0, .. })
    ));
    assert!(matches!(
        support_pairs_fit(&[(&[1.0, 2.0], &[1.0])], &p),
        Err(KernelError::Shape { .. })
    ));
}

#[test]
fn tied_conditions_across_a_chunk_boundary_are_not_flagged() {
    // 10 rows, 2 bins, condition tied at the boundary (rows 4..6 all 5.0)
    let cond = [1.0, 2.0, 3.0, 4.0, 5.0, 5.0, 5.0, 6.0, 7.0, 8.0];
    let act = [9.0, 8.0, 7.0, 6.0, 5.0, 4.0, 3.0, 2.0, 1.0, 0.0];
    let s = support_pairs_fit(&[(&act, &cond)], &pp(2, 1)).unwrap();
    assert_eq!(
        support_pairs_check(&s, &[(&act, &cond)]).unwrap(),
        vec![0; 10]
    );
}

fn bits(s: &PairSummary) -> Vec<u64> {
    [&s.bin_lo, &s.bin_hi, &s.seen_lo, &s.seen_hi]
        .into_iter()
        .flatten()
        .map(|x| x.to_bits())
        .collect()
}

fn pair_data() -> impl Strategy<Value = (Vec<f64>, Vec<f64>)> {
    (1usize..=500).prop_flat_map(|n| {
        // few distinct values so ties are common
        let v = prop::collection::vec((-20i32..20).prop_map(f64::from), n);
        (v.clone(), v)
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn in_sample_rows_never_flagged((a, c) in pair_data(), bins in 1u16..30, n_min in 0u64..30) {
        let s = support_pairs_fit(&[(&a, &c)], &pp(bins, n_min)).unwrap();
        let got = support_pairs_check(&s, &[(&a, &c)]).unwrap();
        prop_assert!(got.iter().all(|&x| x == 0));
    }

    #[test]
    fn determinism((a, c) in pair_data()) {
        let p = pp(10, 5);
        let x = support_pairs_fit(&[(&a, &c)], &p).unwrap();
        let y = support_pairs_fit(&[(&a, &c)], &p).unwrap();
        prop_assert_eq!(x.pair.clone(), y.pair.clone());
        prop_assert_eq!(bits(&x), bits(&y));
    }
}
