use oxy_airdynamic::dist::Support;
use oxy_airdynamic::error::KernelError;
use oxy_airdynamic::reference::{RefKind, concentration, entity_coverage, reference_dists};

const TOL: f64 = 1e-12;
const LEVELS: [f64; 3] = [0.1, 0.5, 0.9];

fn wide() -> Support {
    Support {
        lo: f64::NEG_INFINITY,
        hi: f64::INFINITY,
    }
}

fn nonneg() -> Support {
    Support {
        lo: 0.0,
        hi: f64::INFINITY,
    }
}

#[test]
fn zero_reference_is_point_mass() {
    let past = [Some(5.0), None, Some(1.0)];
    let (buf, ok) = reference_dists(RefKind::Zero, &past, &LEVELS, nonneg()).unwrap();
    assert_eq!(ok, vec![true; 3]);
    let d = buf.view();
    assert_eq!(d.n().unwrap(), 3);
    for i in 0..3 {
        let f = d.row(i);
        assert!(f.cdf_left(0.0).abs() < TOL);
        assert!((f.cdf(0.0) - 1.0).abs() < TOL);
    }
}

#[test]
fn zero_reference_outside_support_is_param() {
    let s = Support { lo: 1.0, hi: 9.0 };
    let r = reference_dists(RefKind::Zero, &[Some(2.0)], &LEVELS, s);
    assert!(matches!(r, Err(KernelError::Param(_))));
}

#[test]
fn bad_levels_are_param() {
    for levels in [&[][..], &[0.5, 0.5][..], &[0.0, 0.5][..], &[0.2, 1.0][..]] {
        let r = reference_dists(RefKind::Zero, &[Some(1.0)], levels, wide());
        assert!(matches!(r, Err(KernelError::Param(_))));
    }
}

#[test]
fn seasonal_naive_missing_past_is_flagged() {
    let past = [
        Some(4.0),
        None,
        Some(f64::NAN),
        Some(f64::INFINITY),
        Some(-3.0),
    ];
    let (buf, ok) = reference_dists(RefKind::SeasonalNaive, &past, &LEVELS, nonneg()).unwrap();
    assert_eq!(ok, vec![true, false, false, false, false]);
    let d = buf.view();
    assert_eq!(buf.values.len(), 15);
    assert_eq!(&buf.values[..3], &[4.0; 3]);
    // Rows filled with 0 sit on the support floor, so they are exact atoms for `Dists`.
    for (i, want) in [(1, 0.0), (2, 0.0), (3, 0.0), (4, 0.0)] {
        let f = d.row(i);
        assert!(f.cdf_left(want).abs() < TOL, "row {i}");
        assert!((f.cdf(want) - 1.0).abs() < TOL, "row {i}");
    }
}

#[test]
fn seasonal_naive_fill_when_zero_outside_support() {
    let s = Support { lo: 2.0, hi: 9.0 };
    let (buf, ok) = reference_dists(RefKind::SeasonalNaive, &[None], &LEVELS, s).unwrap();
    assert_eq!(ok, vec![false]);
    assert_eq!(buf.values, vec![2.0; 3]);
    let s = Support {
        lo: f64::NEG_INFINITY,
        hi: -1.0,
    };
    let (buf, _) = reference_dists(RefKind::SeasonalNaive, &[None], &LEVELS, s).unwrap();
    assert_eq!(buf.values, vec![-1.0; 3]);
}

#[test]
fn entity_coverage_known_values() {
    let c = entity_coverage(&[10.0, 30.0, 60.0], &[true, false, true]).unwrap();
    assert!((c.entity_share - 2.0 / 3.0).abs() < TOL);
    assert!((c.unit_share - 0.7).abs() < TOL);
}

#[test]
fn entity_coverage_edges() {
    let c = entity_coverage(&[], &[]).unwrap();
    assert!((c.entity_share - 1.0).abs() < TOL && (c.unit_share - 1.0).abs() < TOL);
    let c = entity_coverage(&[0.0, 0.0], &[true, false]).unwrap();
    assert!((c.entity_share - 0.5).abs() < TOL);
    assert!((c.unit_share - 1.0).abs() < TOL);
    assert!(matches!(
        entity_coverage(&[1.0], &[true, false]),
        Err(KernelError::Shape { .. })
    ));
    for bad in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            entity_coverage(&[1.0, bad], &[true, true]),
            Err(KernelError::InvalidRow { row: 1, .. })
        ));
    }
}

#[test]
fn concentration_known_values() {
    let c = concentration(&[80.0, 10.0, 10.0], &[false, false, true]).unwrap();
    assert_eq!(c.top_idx, Some(0));
    assert!((c.top_share - 0.8).abs() < TOL);
    assert!((c.new_share - 0.1).abs() < TOL);
}

#[test]
fn concentration_edges() {
    let c = concentration(&[], &[]).unwrap();
    assert_eq!((c.top_idx, c.top_share, c.new_share), (None, 0.0, 0.0));
    let c = concentration(&[0.0, 0.0], &[true, false]).unwrap();
    assert_eq!((c.top_idx, c.top_share, c.new_share), (None, 0.0, 0.0));
    let c = concentration(&[5.0, 5.0], &[false, false]).unwrap();
    assert_eq!(c.top_idx, Some(0));
    assert!((c.top_share - 0.5).abs() < TOL);
    assert!(matches!(
        concentration(&[1.0], &[true, false]),
        Err(KernelError::Shape { .. })
    ));
    assert!(matches!(
        concentration(&[-1.0], &[true]),
        Err(KernelError::InvalidRow { row: 0, .. })
    ));
}

#[test]
fn overflowing_unit_sum_is_param() {
    let u = [f64::MAX, f64::MAX];
    assert!(matches!(
        entity_coverage(&u, &[true, true]),
        Err(KernelError::Param(_))
    ));
    assert!(matches!(
        concentration(&u, &[false, true]),
        Err(KernelError::Param(_))
    ));
}
