//! History length and gaps: no rows, too little history, a missing bucket, join-group keys.

use chrono::NaiveDateTime;

use super::*;

#[tokio::test]
async fn entity_with_no_rows_is_refused() {
    let s = spec(&[("demand", PROJ)]);
    let fake = Fake::default().with("sales.units", None, "A", daily(70, 0, demand));
    let e = input_err(built(&s, &["A", "B"], &fake).await);
    assert_eq!((e.input.as_str(), e.entity.as_str()), ("demand", "B"));
    assert!(e.why.contains("no rows"), "{}", e.why);
}

/// DE-25 (review F1): the reason is stored for every caller who may see the run, so the
/// refused key (an entity, or a pooled input's `group_by` value) goes to the log only.
#[tokio::test]
async fn a_no_rows_refusal_keeps_the_key_out_of_its_reason() {
    let s = spec(&[("demand", PROJ)]);
    let fake = Fake::default().with("sales.units", None, "A", daily(70, 0, demand));
    let e = input_err(built(&s, &["A", "STORE-42"], &fake).await);
    assert_eq!(e.entity, "STORE-42");
    assert!(e.why.contains("no rows"), "{}", e.why);
    assert!(!e.why.contains("STORE-42"), "{}", e.why);
}

#[tokio::test]
async fn entity_under_the_fit_floor_is_refused() {
    // A missing bucket is a zero, so only `fit_only_when` can leave an entity short: B was
    // in stock on 20 of the 70 days.
    let s = spec(&[(
        "demand",
        "{ source: projection, measure: sales.units, time_dimension: sales.day, fit_only_when: in_stock }",
    )]);
    let fake = Fake::default()
        .with("sales.units", None, "A", daily(70, 0, demand))
        .with("sales.units", Some("in_stock"), "A", daily(70, 0, demand))
        .with("sales.units", None, "B", daily(70, 0, demand))
        .with("sales.units", Some("in_stock"), "B", daily(20, 0, demand));
    let e = input_err(built(&s, &["A", "B"], &fake).await);
    assert_eq!((e.input.as_str(), e.entity.as_str()), ("demand", "B"));
    assert!(e.why.contains("56") && e.why.contains("floor"), "{}", e.why);
}

#[tokio::test]
async fn missing_bucket_reads_as_zero_not_a_gap() {
    let s = spec(&[
        ("demand", PROJ),
        (
            "units",
            "{ source: empirical, measure: sales.idx, time_dimension: sales.day }",
        ),
    ]);
    // Intermittent sellers: A sells 30 every third day, B every other day; no row means
    // nothing sold, not a missing reading.
    let every = |n: i64| {
        move |rows: Vec<(NaiveDateTime, f64)>| -> Vec<_> {
            rows.into_iter()
                .enumerate()
                .filter(|(i, _)| *i as i64 % n == 0)
                .map(|(_, r)| r)
                .collect()
        }
    };
    let fake = Fake::default()
        .with("sales.units", None, "A", every(3)(daily(70, 0, |_| 30.0)))
        .with("sales.units", None, "B", every(2)(daily(70, 0, |_| 30.0)))
        .with("sales.idx", None, "A", every(3)(daily(70, 0, |_| 30.0)))
        .with("sales.idx", None, "B", every(2)(daily(70, 0, |_| 30.0)));
    let b = built(&s, &["A", "B"], &fake).await.unwrap();
    for input in ["demand", "units"] {
        let note = &b.1.inputs[input];
        assert_eq!(
            (note.history_steps, note.observable_steps),
            (Some(70), Some(70)),
            "{input}: the group's observable set is not shrunk"
        );
    }
    let p = paths(&b, &["A", "B"], s.seed);
    assert!(
        p["units"].iter().flatten().any(|v| *v == 0.0),
        "an empty day is drawn as 0"
    );
    // The fit reads the zeros: A's level is ~10 a day (30 every third day), not 30.
    let a: Vec<f64> = p["demand"].iter().step_by(2).flatten().copied().collect();
    let mean = a.iter().sum::<f64>() / a.len() as f64;
    assert!((3.0..18.0).contains(&mean), "A's mean path {mean}");
}

#[tokio::test]
async fn entity_younger_than_the_fit_floor_is_refused() {
    // B started selling 3 days ago: the 67 days before its first row are not history it
    // has, so it is refused naming the floor, not fitted on pre-launch zeros.
    let empirical = "{ source: empirical, measure: sales.units, time_dimension: sales.day }";
    for input in [PROJ, empirical] {
        let s = spec(&[("demand", input)]);
        let fake = Fake::default()
            .with("sales.units", None, "A", daily(70, 0, demand))
            .with("sales.units", None, "B", daily(3, 0, demand));
        let e = input_err(built(&s, &["A", "B"], &fake).await);
        assert_eq!(
            (e.input.as_str(), e.entity.as_str()),
            ("demand", "B"),
            "{input}"
        );
        assert!(
            e.why.contains("56") && e.why.contains("floor"),
            "{input}: {}",
            e.why
        );
    }
    // A learned-error forecast's actuals are history too.
    let s = spec(&[(
        "receipts",
        "{ source: forecast, measure: pos.due, time_dimension: pos.day, error_measure: pos.past }",
    )]);
    let future: Vec<_> = (0..14).map(|k| (day(-k), 1.0)).collect();
    let actuals = daily(3, 0, |_| 3.0).into_iter().chain(future).collect();
    let fake = Fake::default().with("pos.due", None, "A", actuals).with(
        "pos.past",
        None,
        "A",
        daily(70, 0, |_| 2.0),
    );
    let e = input_err(built(&s, &["A"], &fake).await);
    assert_eq!((e.input.as_str(), e.entity.as_str()), ("receipts", "A"));
    assert!(e.why.contains("56") && e.why.contains("floor"), "{}", e.why);
}

#[tokio::test]
async fn a_bare_and_a_qualified_time_dimension_are_one_group() {
    let s = spec(&[
        (
            "a",
            "{ source: empirical, measure: sales.a, time_dimension: day }",
        ),
        (
            "b",
            "{ source: empirical, measure: sales.b, time_dimension: sales.day }",
        ),
    ]);
    let fake = Fake::default()
        .with("sales.a", None, "A", daily(70, 0, |k| k as f64))
        .with("sales.b", None, "A", daily(70, 0, |k| 1000.0 + k as f64));
    let b = built(&s, &["A"], &fake).await.unwrap();
    let n = &b.1.inputs;
    assert_eq!(n["a"].group.as_deref(), Some("sales.day"));
    assert_eq!(n["b"].group.as_deref(), Some("sales.day"));
    assert!(!n["a"].independent && !n["b"].independent);
}
