//! An hourly `projection`: the daily total fitted, split across the day by the entity's own
//! weekday × hour shares, and its residuals drawn in phase with the hour of day.

use chrono::{Datelike, Timelike};

use super::*;

/// A kitchen's day: busiest at lunch and dinner, closed outside 11:00 to 20:59.
const SHARE: [(u32, f64); 10] = [
    (11, 0.10),
    (12, 0.18),
    (13, 0.12),
    (14, 0.05),
    (15, 0.04),
    (16, 0.06),
    (17, 0.12),
    (18, 0.17),
    (19, 0.11),
    (20, 0.05),
];

/// Orders a day, Monday to Sunday.
const WEEKDAY: [f64; 7] = [300.0, 285.0, 285.0, 300.0, 345.0, 390.0, 240.0];

fn share(hour: u32) -> f64 {
    SHARE
        .iter()
        .find(|(h, _)| *h == hour)
        .map_or(0.0, |(_, s)| *s)
}

pub(super) fn orders(t: NaiveDateTime) -> f64 {
    let wd = t.weekday().num_days_from_monday() as usize;
    let wobble = 1.0 + 0.03 * ((t.ordinal() as f64) * 1.3).sin();
    WEEKDAY[wd] * wobble * share(t.hour())
}

/// Every hour of `days` whole days before the run's day, then the run's day up to `as_of`.
pub(super) fn hourly(days: i64) -> Vec<(NaiveDateTime, f64)> {
    let start = day(days);
    let hours = days * 24 + i64::from(as_of().hour());
    (0..hours)
        .map(|h| start + Duration::hours(h))
        .map(|t| (t, orders(t)))
        .collect()
}

const PROJ_H: &str = "{ source: projection, measure: pos.orders, time_dimension: pos.hour }";

fn hourly_spec() -> DecisionSpec {
    let mut s = spec(&[("demand", PROJ_H)]);
    s.inputs.remove("lead");
    s.horizon.step = StepUnit::Hour;
    s.horizon.length = 48;
    s
}

#[tokio::test]
async fn hourly_projection_is_the_daily_fit_split_by_hour() {
    let s = hourly_spec();
    let fake = Fake::default().with("pos.orders", None, "A", hourly(70));
    let b = built(&s, &["A"], &fake).await.unwrap();
    let point = &b.3.as_ref().expect("a frozen forecast").series["demand"];
    assert_eq!(point.len(), 48);
    let hour_of = |t: usize| (as_of() + Duration::hours(t as i64)).hour();
    for (t, v) in point.iter().enumerate() {
        if share(hour_of(t)) == 0.0 {
            assert_eq!(*v, 0.0, "closed hour {} at step {t}", hour_of(t));
        }
    }
    // Tuesday is steps 14..38 (the run starts Monday 10:00).
    let tuesday: f64 = point[14..38].iter().sum();
    assert!(
        (tuesday / WEEKDAY[1] - 1.0).abs() < 0.1,
        "Tuesday totals {tuesday}"
    );
    let peak = (14..38)
        .max_by(|a, b| point[*a].total_cmp(&point[*b]))
        .unwrap();
    assert_eq!(hour_of(peak), 12, "{:?}", &point[14..38]);

    // Every sampled path keeps the kitchen closed: a lunch residual never lands at 3 AM.
    for path in &paths_of(&b, &["A"], s.seed, 48)["demand"] {
        for (t, v) in path.iter().enumerate() {
            if share(hour_of(t)) == 0.0 {
                assert!(v.abs() < 1e-6, "step {t} drew {v}");
            }
        }
    }
}

#[tokio::test]
async fn hourly_projection_under_the_fit_floor_is_refused_in_hours() {
    let s = hourly_spec();
    let fake = Fake::default().with("pos.orders", None, "A", hourly(30));
    let e = input_err(built(&s, &["A"], &fake).await);
    assert_eq!((e.input.as_str(), e.entity.as_str()), ("demand", "A"));
    assert!(
        e.why.contains("1344") && e.why.contains("floor"),
        "{}",
        e.why
    );
}

/// A regressor on an hourly projection is fitted on the daily totals: an event day lifts
/// every open hour by 40%, and the forecast's event day carries the lift.
#[tokio::test]
async fn hourly_projection_fits_a_regressor_on_daily_totals() {
    let event = |t: NaiveDateTime| f64::from(t.ordinal() % 9 == 4);
    let rows = hourly(70)
        .into_iter()
        .map(|(t, v)| (t, v * (1.0 + 0.4 * event(t))));
    let flags = (0..(70 * 24 + 48 + 10))
        .map(|h| day(70) + Duration::hours(h))
        .map(|t| (t, event(t)));
    let fake = Fake::default()
        .with("pos.orders", None, "A", rows.collect())
        .with("events.active", None, "A", flags.collect());
    let mut s = hourly_spec();
    // 68 days: masking the event days (one in nine) leaves the daily fit its 56.
    let input = "{ source: projection, measure: pos.orders, time_dimension: pos.hour, \
         lookback: 1632, regressors: [events.active] }";
    s.inputs
        .insert("demand".into(), serde_yaml::from_str(input).unwrap());
    let b = built(&s, &["A"], &fake).await.unwrap();
    let effect = b.1.inputs["demand"].regressors["events.active"];
    assert!((effect - 0.4).abs() < 0.08, "fitted effect {effect}");
}
