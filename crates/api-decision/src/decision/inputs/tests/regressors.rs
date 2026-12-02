//! A `projection`'s `regressors`: series known over the horizon too (a promotion calendar,
//! a holiday flag, booked catering), fitted as multiplicative effects on the fit's residual
//! and applied to its point forecast.

use super::*;

/// Weekly demand, lifted by half on a promotion day.
fn lifted(k: i64, promo: f64) -> f64 {
    demand(k) * (1.0 + 0.5 * promo)
}

/// A promotion every ninth day back, and on days 2 and 9 of the horizon.
fn promo_back(k: i64) -> f64 {
    f64::from(k % 9 == 4)
}

fn promo_ahead(k: i64) -> f64 {
    f64::from(k == 2 || k == 9)
}

const WITH_PROMO: &str = "{ source: projection, measure: sales.units, time_dimension: sales.day, \
     regressors: [{ measure: promos.active }] }";

fn fake(promo_rows: Vec<(NaiveDateTime, f64)>) -> Fake {
    Fake::default()
        .with(
            "sales.units",
            None,
            "A",
            daily(70, 0, |k| lifted(k, promo_back(k))),
        )
        .with("promos.active", None, "A", promo_rows)
}

/// Past promotions and the two ahead, as daily rows (a missing day is no promotion).
fn promos() -> Vec<(NaiveDateTime, f64)> {
    let past = daily(70, 0, promo_back);
    let ahead = (0..14).map(|k| (day(-k), promo_ahead(k)));
    past.into_iter().chain(ahead).collect()
}

#[tokio::test]
async fn projection_regressor_lifts_the_forecast_on_its_days() {
    let s = spec(&[("demand", WITH_PROMO)]);
    let b = built(&s, &["A"], &fake(promos())).await.unwrap();
    let point = &b.3.as_ref().expect("a frozen forecast").series["demand"];
    let plain = built(&spec(&[("demand", PROJ)]), &["A"], &fake(promos()))
        .await
        .unwrap();
    let plain = &plain.3.as_ref().unwrap().series["demand"];
    for k in 0..14 {
        let lift = point[k] / plain[k];
        let want = 1.0 + 0.5 * promo_ahead(k as i64);
        assert!(
            (lift / want - 1.0).abs() < 0.12,
            "day {k}: lift {lift}, want {want}"
        );
    }
    let note = &b.1.inputs["demand"].regressors;
    let effect = note["promos.active"];
    assert!((effect - 0.5).abs() < 0.1, "fitted effect {effect}");
}

/// A regressor that never moved in the history has no effect to fit: its effect is 0 and
/// the note says so, rather than the forecast quietly ignoring it.
#[tokio::test]
async fn projection_regressor_that_never_moved_fits_no_effect() {
    let s = spec(&[("demand", WITH_PROMO)]);
    let never = daily(70, 0, |_| 0.0);
    let ahead: Vec<_> = (0..14).map(|k| (day(-k), promo_ahead(k))).collect();
    let fake = Fake::default()
        .with("sales.units", None, "A", daily(70, 0, demand))
        .with(
            "promos.active",
            None,
            "A",
            never.into_iter().chain(ahead).collect(),
        );
    let b = built(&s, &["A"], &fake).await.unwrap();
    assert_eq!(b.1.inputs["demand"].regressors["promos.active"], 0.0);
    let plain = built(&spec(&[("demand", PROJ)]), &["A"], &fake)
        .await
        .unwrap();
    assert_eq!(
        b.3.unwrap().series["demand"],
        plain.3.unwrap().series["demand"]
    );
}

#[tokio::test]
async fn regressors_are_for_projections_only() {
    let s = spec(&[(
        "demand",
        "{ source: empirical, measure: sales.units, time_dimension: sales.day, \
         regressors: [{ measure: promos.active }] }",
    )]);
    let e = input_err(built(&s, &["A"], &fake(promos())).await);
    assert!(
        e.why.contains("regressors") && e.why.contains("projection"),
        "{}",
        e.why
    );
}
