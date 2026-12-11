//! `edges::resolve`: fitted edges read and fit their two histories, measured edges read an
//! experiment's slope, and every way either can fail names the edge.

use oxy_decision::causal::CoefficientRange;

use super::super::edges::{self, EdgeCoefficients};
use super::*;

const FITTED: &str = "
  ads:
    action: q
    affects: lead
    lag: 1
    form: multiply
    shape: saturating
    at: 100
    source: fitted
    measure: sales.units
    driver_measure: ads.spend
    time_dimension: day
    lookback: 120
";

fn with_causal(causal: &str) -> DecisionSpec {
    parse(&format!("{BASE}causal:{causal}")).unwrap()
}

/// Spend cycles through 0..300 per SKU; units respond a day later, saturating, `c = 0.3`.
fn ads_fake(skus: &[&str]) -> Fake {
    let spend = |k: i64, i: usize| 150.0 + 150.0 * (((k + 3 * i as i64) as f64) / 5.0).sin();
    let mut fake = Fake::default();
    for (i, sku) in skus.iter().enumerate() {
        let level = 40.0 + 10.0 * i as f64;
        let units = move |k: i64| {
            let x = spend(k + 1, i) / 100.0;
            level * (1.0 + 0.3 * 2.0 * x / (1.0 + x)) + ((k * 37) % 11) as f64 / 10.0
        };
        fake = fake
            .with("ads.spend", None, sku, daily(120, 0, move |k| spend(k, i)))
            .with("sales.units", None, sku, daily(120, 0, units));
    }
    fake
}

async fn resolve(
    spec: &DecisionSpec,
    skus: &[&str],
    fake: &Fake,
) -> Result<EdgeCoefficients, DecisionError> {
    edges::resolve(spec, &ents(skus), fake, as_of()).await
}

#[tokio::test]
async fn a_fitted_edge_recovers_the_uplift_from_its_histories() {
    let skus = ["a", "b", "c"];
    let got = resolve(&with_causal(FITTED), &skus, &ads_fake(&skus))
        .await
        .unwrap();
    let r = got.ranges["ads"];
    assert!((r.likely - 0.3).abs() < 0.02, "{r:?}");
    assert!(r.low < r.likely && r.likely < r.high);
    let note = &got.notes["ads"];
    assert_eq!(note["entities"], 3);
    assert_eq!(note["lookback_steps"], 120);
    assert_eq!(note["fitted_without_censoring"], true);
}

#[tokio::test]
async fn an_assumed_edge_is_not_read() {
    let assumed = "
  ads: { action: q, affects: lead, at: 100, source: assumed, coefficient: 0.2 }
";
    let got = resolve(&with_causal(assumed), &["a"], &Fake::default())
        .await
        .unwrap();
    assert!(got.ranges.is_empty());
}

#[tokio::test]
async fn a_fit_that_fails_names_the_edge() {
    // No history at all: nothing to fit.
    let err = resolve(&with_causal(FITTED), &["a"], &Fake::default())
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("causal.ads") && msg.contains("too few observed steps"),
        "{msg}"
    );
}

const MEASURED: &str = "
  ads:
    action: q
    affects: lead
    form: add
    source: measured
    measure: sales.units
    driver_measure: ads.spend
";

fn slope(coefficient: Option<f64>, linear: bool, refs: &[&str]) -> Fake {
    slope_of(coefficient, (linear, false), refs)
}

fn slope_of(coefficient: Option<f64>, (linear, log_linear): (bool, bool), refs: &[&str]) -> Fake {
    let mut fake = Fake::default();
    fake.slopes.insert(
        ("sales.units".into(), "ads.spend".into()),
        DriverSlope {
            coefficient,
            linear,
            log_linear,
            refs: refs.iter().map(|s| s.to_string()).collect(),
        },
    );
    fake
}

const MEASURED_LIFT: &str = "
  ads:
    action: q
    affects: lead
    form: multiply
    at: 100
    source: measured
    measure: sales.units
    driver_measure: ads.spend
";

/// A `log-linear` driver edge is a lift per unit (`ln y = a + b x`), so a multiply edge reads
/// it as its uplift at `at`: `c = exp(b · at) − 1`.
#[tokio::test]
async fn a_measured_multiply_edge_reads_the_experiment_lift_at_its_at() {
    let fake = slope_of(
        Some(0.002),
        (false, true),
        &["experiment:ads-lift@0123456789ab"],
    );
    let got = resolve(&with_causal(MEASURED_LIFT), &["a"], &fake)
        .await
        .unwrap();
    let want = (0.002f64 * 100.0).exp() - 1.0;
    assert_eq!(got.ranges["ads"], CoefficientRange::fixed(want));
    assert_eq!(got.notes["ads"]["lift_per_unit"], 0.002);
    // A per-unit slope has no level to become a lift; a lift is not a per-unit slope.
    let linear = slope_of(Some(0.12), (true, false), &["experiment:x@1"]);
    let err = resolve(&with_causal(MEASURED_LIFT), &["a"], &linear)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not a lift"), "{err}");
    let err = resolve(&with_causal(MEASURED), &["a"], &fake)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not a per-unit slope"), "{err}");
}

#[tokio::test]
async fn a_measured_edge_reads_the_experiment_slope() {
    let fake = slope(Some(0.12), true, &["experiment:ads-test@0123456789ab"]);
    let got = resolve(&with_causal(MEASURED), &["a"], &fake)
        .await
        .unwrap();
    assert_eq!(got.ranges["ads"], CoefficientRange::fixed(0.12));
    assert_eq!(
        got.notes["ads"]["experiments"][0],
        "experiment:ads-test@0123456789ab"
    );
}

#[tokio::test]
async fn a_measured_edge_refuses_what_no_experiment_measured() {
    let cases = [
        (Fake::default(), "declares no driver edge"),
        (
            slope(Some(0.12), true, &["https://example.com"]),
            "declared, not measured",
        ),
        (
            slope(Some(0.12), false, &["experiment:x@1"]),
            "not a per-unit slope",
        ),
        (
            slope(None, true, &["experiment:x@1"]),
            "carries no coefficient",
        ),
    ];
    for (fake, want) in cases {
        let err = resolve(&with_causal(MEASURED), &["a"], &fake)
            .await
            .unwrap_err();
        assert!(err.to_string().contains(want), "{want}: {err}");
    }
}
