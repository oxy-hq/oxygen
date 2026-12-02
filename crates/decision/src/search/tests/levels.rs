//! Levels of the parameter space.

use super::*;

#[test]
fn levels_include_baseline_and_max() {
    let space = fbm_space(&Candidate::new());
    let share = space.levels("fbmSharePct");
    assert_eq!(share.len(), 11);
    assert!(share.contains(&75.0));
    assert_eq!(share.last(), Some(&100.0));
    assert_eq!(
        space.levels("coverMinDays"),
        &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]
    );
    assert_eq!(space.levels("allowZero"), &[0.0, 1.0]);
    assert_eq!(space.size(), 154);
    assert_eq!(
        space.defaults(),
        cand(&[
            ("fbmSharePct", 75.0),
            ("coverMinDays", 3.0),
            ("allowZero", 0.0)
        ])
    );

    // A live value off the step grid is still a level; `max` is added when the step
    // does not land on it; float drift does not leak into the levels.
    let ps = params(vec![
        ("p", number(0.0, 1.0, Some(0.3), 0.3, None)),
        ("q", number(0.0, 1.0, Some(0.05), 0.15, None)),
    ]);
    let space = ParameterSpace::new(&ps, &cand(&[("p", 0.45)]));
    assert_eq!(space.levels("p"), &[0.0, 0.3, 0.45, 0.6, 0.9, 1.0]);
    assert_eq!(space.levels("q").len(), 21);
    assert!(space.levels("q").contains(&0.15));
    assert!(space.levels("q").contains(&0.35));
}

#[test]
fn unstepped_numbers_wide_ints_and_enums() {
    let ps = params(vec![
        ("n", number(0.0, 10.0, None, 2.5, None)),
        ("w", int(0, 100, 50)),
        (
            "e",
            ParameterSpec::Enum {
                values: vec!["low".into(), "mid".into(), "high".into()],
                default: "mid".into(),
            },
        ),
    ]);
    let space = ParameterSpace::new(&ps, &Candidate::new());
    assert_eq!(space.levels("n"), &[0.0, 2.5, 5.0, 7.5, 10.0]);
    assert_eq!(DEFAULT_LEVELS, 5);
    assert_eq!(
        space.levels("w"),
        &[0.0, 13.0, 25.0, 38.0, 50.0, 63.0, 75.0, 88.0, 100.0]
    );
    assert_eq!(space.levels("e"), &[0.0, 1.0, 2.0]);
    assert_eq!(space.defaults()["e"], 1.0);
}

#[test]
fn max_step_keeps_levels_within_reach() {
    let ps = params(vec![(
        "fbmSharePct",
        number(50.0, 100.0, Some(5.0), 75.0, Some(10.0)),
    )]);
    let at = |v: f64| ParameterSpace::new(&ps, &cand(&[("fbmSharePct", v)]));
    assert_eq!(
        at(75.0).levels("fbmSharePct"),
        &[65.0, 70.0, 75.0, 80.0, 85.0]
    );
    assert_eq!(at(95.0).levels("fbmSharePct"), &[85.0, 90.0, 95.0, 100.0]);
}

#[test]
fn an_extreme_int_span_gives_bounded_levels() {
    let wide = |max_step: Option<i64>| {
        let ps = params(vec![(
            "w",
            ParameterSpec::Int {
                min: i64::MIN,
                max: i64::MAX,
                default: 0,
                max_step,
            },
        )]);
        ParameterSpace::new(&ps, &Candidate::new())
    };
    let space = wide(None);
    let levels = space.levels("w");
    assert_eq!(levels.len(), 9, "{levels:?}");
    assert!(levels.iter().all(|v| v.is_finite() && *v == v.round()));
    assert!(levels.contains(&0.0));
    assert!(levels.windows(2).all(|w| w[0] < w[1]));
    // max_step on a wide int spreads its 9 levels over the reach window around live.
    assert_eq!(
        wide(Some(5)).levels("w"),
        &[-5.0, -4.0, -3.0, -1.0, 0.0, 1.0, 3.0, 4.0, 5.0]
    );
}

#[test]
fn levels_through_zero_are_clean() {
    let ps = params(vec![
        // Live values off zero, so the zero level is the step grid's own, not the baseline's.
        ("s", number(-0.3, 0.3, Some(0.1), -0.1, None)),
        ("u", number(-0.3, 0.3, None, 0.3, None)),
        ("tiny", number(-1e-300, 1e-300, Some(1e-301), 0.0, None)),
        ("huge", number(-f64::MAX, f64::MAX, None, 0.0, None)),
    ]);
    let space = ParameterSpace::new(&ps, &Candidate::new());
    assert_eq!(space.levels("s"), &[-0.3, -0.2, -0.1, 0.0, 0.1, 0.2, 0.3]);
    assert_eq!(space.levels("u"), &[-0.3, -0.15, 0.0, 0.15, 0.3]);
    for name in ["s", "u", "tiny", "huge"] {
        let levels = space.levels(name);
        assert!(levels.iter().all(|v| v.is_finite()), "{name}: {levels:?}");
        assert!(
            levels.iter().all(|v| v.to_bits() != (-0.0f64).to_bits()),
            "{name}: {levels:?}"
        );
        assert!(levels.windows(2).all(|w| w[0] < w[1]), "{name}: {levels:?}");
    }
    assert_eq!(space.levels("tiny").len(), 21);
    assert_eq!(space.levels("huge").len(), 5);
}

#[test]
fn an_unvalidated_fine_step_is_capped_at_max_levels() {
    // Validation refuses this spec; the level builder must still not allocate past the cap.
    let ps = params(vec![("p", number(0.0, 100_000.0, Some(1.0), 0.0, None))]);
    let levels = ParameterSpace::new(&ps, &Candidate::new())
        .levels("p")
        .to_vec();
    assert!(levels.len() <= MAX_LEVELS, "{}", levels.len());
    assert_eq!(levels.last(), Some(&100_000.0));
    let ps = params(vec![("p", number(0.0, 1e6, Some(1e-6), 0.0, None))]);
    assert!(
        ParameterSpace::new(&ps, &Candidate::new())
            .levels("p")
            .len()
            <= MAX_LEVELS
    );
}

#[test]
fn max_step_on_unstepped_numbers_and_wide_ints_spreads_over_the_reach_window() {
    let ps = params(vec![
        ("n", number(0.0, 10.0, None, 5.0, Some(2.0))),
        ("edge", number(0.0, 10.0, None, 9.0, Some(2.0))),
        (
            "w",
            ParameterSpec::Int {
                min: 0,
                max: 100,
                default: 50,
                max_step: Some(10),
            },
        ),
        (
            "near",
            ParameterSpec::Int {
                min: 0,
                max: 100,
                default: 50,
                max_step: Some(1),
            },
        ),
    ]);
    let space = ParameterSpace::new(&ps, &Candidate::new());
    assert_eq!(space.levels("n"), &[3.0, 4.0, 5.0, 6.0, 7.0]);
    // Clipped to the bounds, live kept.
    assert_eq!(space.levels("edge"), &[7.0, 7.75, 8.5, 9.0, 9.25, 10.0]);
    assert_eq!(
        space.levels("w"),
        &[40.0, 43.0, 45.0, 48.0, 50.0, 53.0, 55.0, 58.0, 60.0]
    );
    assert_eq!(space.levels("near"), &[49.0, 50.0, 51.0]);
    // Around a live value other than the default.
    let space = ParameterSpace::new(&ps, &cand(&[("n", 1.0)]));
    assert_eq!(space.levels("n"), &[0.0, 0.75, 1.0, 1.5, 2.25, 3.0]);
}

#[test]
fn a_live_value_past_its_reach_outside_the_bounds_searches_only_itself() {
    // Reach window [190, 210] ∩ [0, 100] is empty: no level in bounds is within reach, so
    // the live value is the only level. It used to flip to [190, 100] and search 190.
    let wide = |live: i64| {
        let ps = params(vec![(
            "w",
            ParameterSpec::Int {
                min: 0,
                max: 100,
                default: 50,
                max_step: Some(10),
            },
        )]);
        ParameterSpace::new(&ps, &cand(&[("w", live as f64)]))
            .levels("w")
            .to_vec()
    };
    assert_eq!(wide(200), vec![200.0]);
    assert_eq!(wide(-50), vec![-50.0]);
    // Within reach of a bound: the in-bounds part of the window, plus live.
    assert_eq!(wide(105), vec![95.0, 96.0, 97.0, 98.0, 99.0, 100.0, 105.0]);
    let ps = params(vec![("n", number(0.0, 100.0, None, 50.0, Some(10.0)))]);
    let space = ParameterSpace::new(&ps, &cand(&[("n", 200.0)]));
    assert_eq!(space.levels("n"), &[200.0]);
}
