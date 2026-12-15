use oxy_airdynamic::error::KernelError;
use oxy_airdynamic::group::{GroupRows, group_residual};
use oxy_airdynamic::normal::norm_ppf;
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

#[test]
fn group_residual_unit_variance() {
    let mut rng = StdRng::seed_from_u64(3);
    let (steps, n) = (2000usize, 8usize);
    let (mut g, mut t, mut z) = (vec![], vec![], vec![]);
    for step in 0..steps {
        for _ in 0..n {
            g.push(0u32);
            t.push(step as i64);
            z.push(norm_ppf(rng.random_range(1e-9..1.0 - 1e-9)));
        }
    }
    let rows = GroupRows {
        group_idx: &g,
        t: &t,
        z: &z,
    };
    let out = group_residual(&rows, 5).unwrap();
    let m = out.z_tilde.len() as f64;
    let mean = out.z_tilde.iter().sum::<f64>() / m;
    let var = out.z_tilde.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / m;
    assert!((var - 1.0).abs() < 0.05, "{var}");
    assert_eq!(out.group_z.len(), steps);
    assert_eq!(out.group_z[0].0, 0);
}

#[test]
fn group_below_n_min_passes_through() {
    let rows = GroupRows {
        group_idx: &[0, 0, 1, 1, 1],
        t: &[1, 1, 1, 1, 1],
        z: &[1.0, 3.0, 1.0, 2.0, 6.0],
    };
    let out = group_residual(&rows, 3).unwrap();
    assert_eq!(&out.z_tilde[..2], &[1.0, 3.0]);
    // group 1: mean 3, n=3, scale sqrt(1.5)
    let s = 1.5_f64.sqrt();
    assert!((out.z_tilde[2] - (-2.0 * s)).abs() < 1e-12);
    assert!((out.z_tilde[4] - 3.0 * s).abs() < 1e-12);
    assert_eq!(out.group_z.len(), 1);
    let (g, t, v) = out.group_z[0];
    assert_eq!((g, t), (1, 1));
    assert!((v - 3.0 * 3.0_f64.sqrt()).abs() < 1e-12);
}

#[test]
fn group_refusals() {
    let ok = GroupRows {
        group_idx: &[0, 0],
        t: &[1, 1],
        z: &[0.0, 1.0],
    };
    assert!(matches!(group_residual(&ok, 1), Err(KernelError::Param(_))));
    let unsorted = GroupRows {
        group_idx: &[1, 0],
        t: &[1, 1],
        z: &[0.0, 1.0],
    };
    assert!(matches!(
        group_residual(&unsorted, 2),
        Err(KernelError::InvalidRow { row: 1, .. })
    ));
    let nan = GroupRows {
        group_idx: &[0, 0],
        t: &[1, 1],
        z: &[0.0, f64::NAN],
    };
    assert!(matches!(
        group_residual(&nan, 2),
        Err(KernelError::InvalidRow { row: 1, .. })
    ));
    let short = GroupRows {
        group_idx: &[0],
        t: &[1, 1],
        z: &[0.0, 1.0],
    };
    assert!(matches!(
        group_residual(&short, 2),
        Err(KernelError::Shape { .. })
    ));
}
