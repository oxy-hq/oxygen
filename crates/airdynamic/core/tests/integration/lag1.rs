use oxy_airdynamic::cusum::DetectorRows;
use oxy_airdynamic::error::KernelError;
use oxy_airdynamic::lag1::{Lag1State, benjamini_hochberg, lag1_test, lag1_update};
use oxy_airdynamic::normal::norm_ppf;
use proptest::prelude::*;
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

fn normal(rng: &mut StdRng) -> f64 {
    norm_ppf(rng.random_range(1e-9..1.0 - 1e-9))
}

fn run(z: &[f64]) -> Lag1State {
    let t: Vec<i64> = (1..=z.len() as i64).collect();
    let key = vec![0u32; z.len()];
    let mut st = vec![Lag1State::default()];
    lag1_update(
        &mut st,
        &DetectorRows {
            key_idx: &key,
            t: &t,
            z,
        },
        1,
    )
    .unwrap();
    st.remove(0)
}

#[test]
fn lag1_detects_ar1() {
    let mut rng = StdRng::seed_from_u64(7);
    let c = (1.0_f64 - 0.36).sqrt();
    let mut z = vec![normal(&mut rng)];
    for _ in 1..400 {
        let prev = *z.last().unwrap();
        z.push(0.6 * prev + c * normal(&mut rng));
    }
    let r = lag1_test(&[run(&z)]);
    assert!(r[0].p < 0.01, "{:?}", r[0]);
    assert!(r[0].rho > 0.3);
    let mut rng = StdRng::seed_from_u64(11);
    let iid: Vec<f64> = (0..400).map(|_| normal(&mut rng)).collect();
    let r = lag1_test(&[run(&iid)]);
    assert!(r[0].p > 0.01, "{:?}", r[0]);
}

#[test]
fn lag1_gap_makes_no_pair_but_resets_last() {
    let mut st = vec![Lag1State::default()];
    let rows = DetectorRows {
        key_idx: &[0, 0, 0],
        t: &[1, 3, 4],
        z: &[1.0, 2.0, 3.0],
    };
    lag1_update(&mut st, &rows, 1).unwrap();
    assert_eq!(
        (st[0].m, st[0].sxy, st[0].sxx, st[0].syy),
        (1, 6.0, 4.0, 9.0)
    );
    assert_eq!((st[0].last_t, st[0].last_z), (4, 3.0));
    assert_eq!(Lag1State::default().last_t, i64::MIN);
}

#[test]
fn lag1_degenerate_is_null() {
    let r = lag1_test(&[Lag1State::default(), run(&[0.0, 0.0, 0.0])]);
    for x in r {
        assert_eq!((x.rho, x.stat, x.p), (0.0, 0.0, 1.0));
    }
}

#[test]
fn lag1_refuses_disorder() {
    let mut st = vec![Lag1State::default()];
    let rows = DetectorRows {
        key_idx: &[0, 0],
        t: &[2, 2],
        z: &[0.0, 0.0],
    };
    assert!(matches!(
        lag1_update(&mut st, &rows, 1),
        Err(KernelError::InvalidRow { row: 1, .. })
    ));
    assert_eq!(st[0], Lag1State::default());
}

#[test]
fn bh_known_values() {
    let p = [0.001, 0.008, 0.039, 0.041, 0.6];
    assert_eq!(
        benjamini_hochberg(&p, 0.05),
        [true, true, false, false, false]
    );
    assert_eq!(benjamini_hochberg(&p, 0.0), [false; 5]);
    assert_eq!(benjamini_hochberg(&p, 1.5), [false; 5]);
    assert_eq!(benjamini_hochberg(&[f64::NAN, 0.001], 0.05), [false, true]);
    // NaN counts in m: with m = 1 the 0.03 would pass (0.03 <= 0.05)
    assert_eq!(benjamini_hochberg(&[f64::NAN, 0.03], 0.05), [false, false]);
    assert!(benjamini_hochberg(&[], 0.05).is_empty());
    // ties share the cutoff
    assert_eq!(benjamini_hochberg(&[0.02, 0.02], 0.05), [true, true]);
}

proptest! {
    #[test]
    fn lag1_split_invariance(
        zs in prop::collection::vec(-3.0f64..3.0, 2..60),
        cut in 0usize..60,
    ) {
        let cut = cut.min(zs.len());
        let t: Vec<i64> = (1..=zs.len() as i64).collect();
        let key = vec![0u32; zs.len()];
        let mut whole = vec![Lag1State::default()];
        let rows = DetectorRows { key_idx: &key, t: &t, z: &zs };
        lag1_update(&mut whole, &rows, 1).unwrap();
        let mut split = vec![Lag1State::default()];
        for (a, b) in [(0, cut), (cut, zs.len())] {
            let r = DetectorRows { key_idx: &key[a..b], t: &t[a..b], z: &zs[a..b] };
            lag1_update(&mut split, &r, 1).unwrap();
        }
        prop_assert_eq!(whole, split);
    }
}

#[test]
fn lag1_refuses_a_non_positive_step() {
    let rows = DetectorRows {
        key_idx: &[0],
        t: &[1],
        z: &[0.5],
    };
    for step in [0, -1, i64::MIN] {
        let mut st = vec![Lag1State::default()];
        assert!(matches!(
            lag1_update(&mut st, &rows, step),
            Err(KernelError::Param(_))
        ));
        assert_eq!(st[0], Lag1State::default());
    }
}
