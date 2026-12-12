use super::*;

/// `days` daily buckets from 2026-01-01, with a weekly cycle on a rising
/// trend — the shape MSTL is meant to decompose.
fn seasonal_series(days: usize) -> Vec<(NaiveDate, f64)> {
    let start = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
    (0..days)
        .map(|i| {
            let weekday = (i % 7) as f64;
            (
                start + chrono::Duration::days(i as i64),
                100.0 + i as f64 * 0.5 + weekday * 10.0,
            )
        })
        .collect()
}

fn inputs(history: &[(NaiveDate, f64)], horizon: usize) -> ProjectInputs<'_> {
    ProjectInputs {
        history,
        granularity: Granularity::Day,
        seasonal_periods: Vec::new(),
        horizon,
        interval_level: DEFAULT_INTERVAL_LEVEL,
    }
}

#[test]
fn projects_the_requested_number_of_buckets_in_calendar_order() {
    let history = seasonal_series(120);
    let out = project(inputs(&history, 14)).expect("120 daily buckets is well past the floor");
    assert_eq!(out.len(), 14);
    // Continues the history's calendar rather than restarting it.
    assert_eq!(out[0].date, NaiveDate::from_ymd_opt(2026, 5, 1).unwrap());
    for pair in out.windows(2) {
        assert_eq!(pair[1].date, pair[0].date + chrono::Duration::days(1));
    }
}

#[test]
fn every_point_sits_inside_its_own_interval() {
    let out = project(inputs(&seasonal_series(120), 7)).expect("fits");
    for bucket in &out {
        assert!(
            bucket.lower <= bucket.point && bucket.point <= bucket.upper,
            "point {} outside [{}, {}]",
            bucket.point,
            bucket.lower,
            bucket.upper
        );
    }
}

fn spiky(days: usize) -> Vec<(NaiveDate, f64)> {
    let mut s = seasonal_series(days);
    for (i, (_, v)) in s.iter_mut().enumerate() {
        *v += ((i * 7919) % 13) as f64 - 6.0;
    }
    s
}

#[test]
fn fit_point_matches_project_point() {
    let history = spiky(120);
    let projected = project(inputs(&history, 14)).unwrap();
    let fit = fit_projection(inputs(&history, 14), None).unwrap();
    assert_eq!(fit.point.len(), 14);
    for (a, b) in fit.point.iter().zip(&projected) {
        assert!((a - b.point).abs() < 1e-9, "{a} vs {}", b.point);
    }
    assert_eq!(fit.periods, vec![7]);
    assert_eq!(
        fit.last_bucket,
        NaiveDate::from_ymd_opt(2026, 4, 30).unwrap()
    );
}

#[test]
fn residuals_sum_to_series_minus_fitted() {
    let history = spiky(120);
    let fit = fit_projection(inputs(&history, 7), None).unwrap();
    let prepared = prepare(&inputs(&history, 7)).unwrap();
    assert_eq!(fit.residuals.len(), prepared.values.len());
    let ets = AutoETS::new(1, "ZZN").unwrap();
    let fitted = MSTLModel::new(prepared.periods.clone(), AutoETSTrendModel::from(ets))
        .fit(&prepared.values)
        .unwrap();
    let r = fitted.fit();
    for (i, res) in fit.residuals.iter().enumerate() {
        let res = res.expect("unmasked step has a residual");
        let explained = r.trend()[i] as f64 + r.seasonal().iter().map(|s| s[i] as f64).sum::<f64>();
        assert!(
            (prepared.values[i] - explained - res).abs() < 1e-2,
            "step {i}: {} - {explained} != {res}",
            prepared.values[i]
        );
    }
}

#[test]
fn masked_steps_have_no_residual() {
    let history = spiky(120);
    let mut mask = vec![true; 120];
    mask[40] = false;
    mask[41] = false;
    let fit = fit_projection(inputs(&history, 7), Some(&mask)).unwrap();
    assert_eq!(fit.residuals.len(), 120);
    for (i, r) in fit.residuals.iter().enumerate() {
        assert_eq!(r.is_none(), i == 40 || i == 41, "step {i}");
    }
}

#[test]
fn gap_filled_steps_have_no_residual() {
    let mut history = spiky(120);
    let missing = history.remove(60).0;
    let fit = fit_projection(inputs(&history, 7), None).unwrap();
    assert_eq!(fit.residuals.len(), 120);
    let idx = (missing - history[0].0).num_days() as usize;
    for (i, r) in fit.residuals.iter().enumerate() {
        assert_eq!(r.is_none(), i == idx, "step {i}");
    }
}

#[test]
fn too_little_history_is_not_enough_history() {
    let err = fit_projection(inputs(&seasonal_series(21), 7), None).unwrap_err();
    assert!(
        matches!(err, ProjectError::NotEnoughHistory { got: 21, .. }),
        "{err:?}"
    );
}

/// The whole reason this module has a gate: 21 daily buckets clears MSTL's
/// algebraic floor and would happily project a ramp forward.
#[test]
fn refuses_a_series_under_the_statistical_floor() {
    let err = project(inputs(&seasonal_series(21), 7)).unwrap_err();
    assert_eq!(
        err,
        ProjectError::NotEnoughHistory {
            needed: gates::min_history_buckets(Granularity::Day, &[7]),
            got: 21,
        }
    );
}

/// Gaps are not history. A window long enough only because most of it was
/// invented must refuse exactly as a short one does.
#[test]
fn imputed_buckets_do_not_count_toward_the_floor() {
    let dense = seasonal_series(120);
    // Keep the first 20 and the last, so `fill_gaps` invents the middle.
    let mut sparse: Vec<_> = dense[..20].to_vec();
    sparse.push(*dense.last().unwrap());
    let err = project(inputs(&sparse, 7)).unwrap_err();
    assert!(
        matches!(err, ProjectError::NotEnoughHistory { got: 21, .. }),
        "measured buckets should be counted, got {err:?}"
    );
}

#[test]
fn refuses_a_zero_horizon_before_touching_the_series() {
    assert_eq!(
        project(inputs(&[], 0)).unwrap_err(),
        ProjectError::ZeroHorizon
    );
}

/// Monthly asks for two cycles, not eight — eight years would disable it.
#[test]
fn monthly_uses_the_monthly_floor() {
    let start = NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
    let history: Vec<(NaiveDate, f64)> = (0..30)
        .scan(start, |date, i| {
            let current = *date;
            *date = advance_period(*date, Granularity::Month);
            Some((current, 1000.0 + (i % 12) as f64 * 50.0))
        })
        .collect();
    let out = project(ProjectInputs {
        history: &history,
        granularity: Granularity::Month,
        seasonal_periods: Vec::new(),
        horizon: 3,
        interval_level: DEFAULT_INTERVAL_LEVEL,
    })
    .expect("30 monthly buckets clears the 24-bucket monthly floor");
    assert_eq!(out.len(), 3);
    // Month starts, not 31-day jumps.
    assert_eq!(out[0].date, NaiveDate::from_ymd_opt(2022, 7, 1).unwrap());
}
