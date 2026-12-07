//! `build::sources` over a fake [`SeriesReader`]: history in, sources, notes and as-of out.

use crate::decision::inputs::SeriesQuery;
use std::collections::BTreeMap;
use std::sync::Mutex;

use async_trait::async_trait;
use chrono::{Duration, NaiveDate, NaiveDateTime};
use oxy_decision::inputs::materialize;
use oxy_decision::spec::{InputSpec, StepUnit};
use oxy_decision::{DecisionError, DecisionSpec, InputSource, parse};

use super::{Built, DriverSlope, SeriesReader, build};

mod budget;
mod censoring;
mod edges;
mod forecast_view;
mod history;
mod hourly;
mod regressors;
mod staffing;

type Rows = BTreeMap<String, Vec<(NaiveDateTime, f64)>>;

/// Series keyed `(measure, filter)`; each read is recorded.
#[derive(Default)]
struct Fake {
    series: BTreeMap<(String, Option<String>), Rows>,
    attrs: BTreeMap<String, String>,
    slopes: BTreeMap<(String, String), DriverSlope>,
    reads: Mutex<Vec<(String, String, (NaiveDateTime, NaiveDateTime))>>,
    /// Every series read fails with this, as a warehouse does.
    fail: Option<String>,
}

impl Fake {
    fn with(
        mut self,
        measure: &str,
        filter: Option<&str>,
        entity: &str,
        rows: Vec<(NaiveDateTime, f64)>,
    ) -> Self {
        (self
            .series
            .entry((measure.into(), filter.map(str::to_string)))
            .or_default())
        .insert(entity.into(), rows);
        self
    }
}

#[async_trait]
impl SeriesReader for Fake {
    async fn series(&self, q: SeriesQuery<'_>) -> Result<Rows, String> {
        let SeriesQuery {
            measure,
            time_dimension,
            entity_key: _entity_key,
            granularity: _granularity,
            period,
            filter,
        } = q;
        self.reads
            .lock()
            .unwrap()
            .push((measure.into(), time_dimension.into(), period));
        if let Some(why) = &self.fail {
            return Err(why.clone());
        }
        let all = self
            .series
            .get(&(measure.into(), filter.map(str::to_string)));
        Ok((all.into_iter().flatten())
            .map(|(k, rows)| {
                let kept = rows.iter().filter(|(t, _)| *t >= period.0 && *t < period.1);
                (k.clone(), kept.copied().collect::<Vec<_>>())
            })
            .filter(|(_, rows)| !rows.is_empty())
            .collect())
    }

    async fn attribute(
        &self,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<BTreeMap<String, String>, String> {
        Ok(self.attrs.clone())
    }

    async fn driver_slope(
        &self,
        target: &str,
        driver: &str,
    ) -> Result<Option<DriverSlope>, String> {
        Ok(self.slopes.get(&(target.into(), driver.into())).cloned())
    }
}

const BASE: &str = r#"
name: t
module: functions/t.decision.ts
entities: { topic: skus, key: sku }
horizon: { step: day, length: 14 }
scenarios: 4
seed: 7
inputs:
  lead: { source: custom }
state: { stock: number }
policies: [{ export: p }]
parameters:
  q: { type: int, min: 0, max: 5, default: 0 }
outputs: [sold]
metrics:
  lost: { sum: "sold" }
goal: { minimize: "p50(lost)" }
"#;

fn spec(inputs: &[(&str, &str)]) -> DecisionSpec {
    let mut s = parse(BASE).unwrap();
    for (name, yaml) in inputs {
        let input: InputSpec = serde_yaml::from_str(yaml).unwrap();
        s.inputs.insert(name.to_string(), input);
    }
    s
}

fn as_of() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 11, 9)
        .unwrap()
        .and_hms_opt(10, 0, 0)
        .unwrap()
}

/// The `k`-th day before the run's day (1 = yesterday).
fn day(k: i64) -> NaiveDateTime {
    as_of().date().and_hms_opt(0, 0, 0).unwrap() - Duration::days(k)
}

/// `days` daily rows ending `skip` days before yesterday, valued `f(k)` (k days back).
fn daily(days: i64, skip: i64, f: impl Fn(i64) -> f64) -> Vec<(NaiveDateTime, f64)> {
    (1 + skip..=days + skip)
        .rev()
        .map(|k| (day(k), f(k)))
        .collect()
}

/// A weekly-seasonal demand series with a little deterministic noise.
fn demand(k: i64) -> f64 {
    20.0 + 5.0 * ((k % 7) as f64 / 7.0 * std::f64::consts::TAU).sin() + ((k * 37) % 11) as f64 / 5.0
}

const PROJ: &str = "{ source: projection, measure: sales.units, time_dimension: sales.day }";

fn ents(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
}

async fn built(
    spec: &DecisionSpec,
    entities: &[&str],
    fake: &Fake,
) -> Result<Built, DecisionError> {
    build::sources(spec, &ents(entities), fake, as_of()).await
}

/// Every built source's paths for `entities`, scenarios 0..4.
fn paths(b: &Built, entities: &[&str], seed: u64) -> BTreeMap<String, Vec<Vec<f64>>> {
    paths_of(b, entities, seed, 14)
}

/// [`paths`], `steps` long.
fn paths_of(
    b: &Built,
    entities: &[&str],
    seed: u64,
    steps: usize,
) -> BTreeMap<String, Vec<Vec<f64>>> {
    let sources: BTreeMap<String, Box<dyn InputSource + '_>> = (b.0.iter())
        .map(|(k, v)| {
            (
                k.clone(),
                Box::new(Borrowed(v.as_ref())) as Box<dyn InputSource + '_>,
            )
        })
        .collect();
    materialize(&sources, &ents(entities), &[0, 1, 2, 3], steps, seed).unwrap()
}

/// Lets a test sample a built source without taking it.
struct Borrowed<'a>(&'a (dyn InputSource + Send + Sync));

impl InputSource for Borrowed<'_> {
    fn path(
        &self,
        input: &str,
        entity: &str,
        scenario: u32,
        rng: &mut oxy_decision::Rng,
        steps: usize,
    ) -> Result<Vec<f64>, oxy_decision::InputError> {
        self.0.path(input, entity, scenario, rng, steps)
    }
}

fn input_err(r: Result<Built, DecisionError>) -> oxy_decision::InputError {
    match r {
        Err(DecisionError::Input(e)) => e,
        Err(e) => panic!("expected an input refusal, got {e}"),
        Ok(_) => panic!("expected an input refusal, got sources"),
    }
}

#[tokio::test]
async fn projection_input_builds_from_series() {
    let s = spec(&[("demand", PROJ)]);
    let fake = Fake::default().with("sales.units", None, "A", daily(70, 0, demand));
    let b = built(&s, &["A"], &fake).await.unwrap();
    assert_eq!(
        b.0.keys().collect::<Vec<_>>(),
        vec!["demand"],
        "custom inputs keep the sampler"
    );
    let note = &b.1.inputs["demand"];
    assert_eq!(
        (note.history_steps, note.observable_steps),
        (Some(70), Some(70))
    );
    let rows = &paths(&b, &["A"], s.seed)["demand"];
    assert_eq!(rows.len(), 4);
    for row in rows {
        assert_eq!(row.len(), 14);
        let mean = row.iter().sum::<f64>() / 14.0;
        assert!(
            row.iter().all(|v| v.is_finite()) && (10.0..35.0).contains(&mean),
            "{row:?}"
        );
    }
    // The default lookback is 8 weekly cycles plus the horizon, ending yesterday.
    let reads = fake.reads.lock().unwrap();
    assert_eq!(reads[0].2, (day(70), day(0)));
}

#[tokio::test]
async fn fit_only_when_masks_out_of_stock_days() {
    let s = spec(&[
        (
            "demand",
            "{ source: projection, measure: sales.units, time_dimension: sales.day, fit_only_when: in_stock }",
        ),
        (
            "price",
            "{ source: empirical, measure: sales.price, time_dimension: sales.day, fit_only_when: in_stock }",
        ),
    ]);
    // Out of stock 20..=25 days back: the in-stock reads skip them; the price that week is 999.
    let stocked = |rows: Vec<(NaiveDateTime, f64)>| -> Vec<_> {
        rows.into_iter()
            .filter(|(t, _)| !(day(25)..=day(20)).contains(t))
            .collect()
    };
    let price = |k: i64| {
        if (20..=25).contains(&k) {
            999.0
        } else {
            3.0 + (k % 5) as f64
        }
    };
    let fake = Fake::default()
        .with("sales.units", None, "A", daily(70, 0, demand))
        .with(
            "sales.units",
            Some("in_stock"),
            "A",
            stocked(daily(70, 0, demand)),
        )
        .with("sales.price", None, "A", daily(70, 0, price))
        .with(
            "sales.price",
            Some("in_stock"),
            "A",
            stocked(daily(70, 0, price)),
        );
    let b = built(&s, &["A"], &fake).await.unwrap();
    for input in ["demand", "price"] {
        let note = &b.1.inputs[input];
        assert_eq!(note.observable_steps, Some(64), "{input}");
        assert!(!note.fitted_without_censoring, "{input}");
    }
    for row in &paths(&b, &["A"], s.seed)["price"] {
        assert!(
            row.iter().all(|v| *v < 999.0),
            "drew an out-of-stock day: {row:?}"
        );
    }
}

#[tokio::test]
async fn inputs_on_one_time_dimension_share_a_group() {
    let s = spec(&[
        (
            "a",
            "{ source: empirical, measure: sales.a, time_dimension: sales.day }",
        ),
        (
            "b",
            "{ source: empirical, measure: sales.b, time_dimension: sales.day }",
        ),
        (
            "c",
            "{ source: empirical, measure: other.c, time_dimension: other.day }",
        ),
    ]);
    let fake = Fake::default()
        .with("sales.a", None, "A", daily(70, 0, |k| k as f64))
        .with("sales.b", None, "A", daily(70, 0, |k| 1000.0 + k as f64))
        .with("other.c", None, "A", daily(70, 0, |k| k as f64));
    let b = built(&s, &["A"], &fake).await.unwrap();
    let n = &b.1.inputs;
    assert_eq!(n["a"].group.as_deref(), Some("sales.day"));
    assert_eq!(n["b"].group, n["a"].group);
    assert!(!n["a"].independent && !n["b"].independent && n["c"].independent);
    let p = paths(&b, &["A"], s.seed);
    for (ra, rb) in p["a"].iter().zip(&p["b"]) {
        let shifted: Vec<f64> = ra.iter().map(|v| v + 1000.0).collect();
        assert_eq!(&shifted, rb, "one draw of dates per group and scenario");
    }
    assert_ne!(p["a"], p["c"], "another group draws its own dates");
}

#[tokio::test]
async fn as_of_records_latest_bucket() {
    let s = spec(&[("demand", PROJ)]);
    // The last row is 4 days back: the bucket the run read up to.
    let fake = Fake::default().with("sales.units", None, "A", daily(66, 3, demand));
    let b = built(&s, &["A"], &fake).await.unwrap();
    let at = &b.2.0["demand"];
    assert_eq!(at.latest_bucket, Some(day(4)));
    let mut column = serde_json::json!({ "initialState": "t" });
    b.2.merge_into(&mut column);
    assert_eq!(column["inputs.demand.latest_bucket"], "2026-11-05T00:00:00");
    assert!(column["inputs.demand.queried_at"].is_string());
    assert_eq!(column["initialState"], "t");
}

#[tokio::test]
async fn notes_flag_uncensored_and_independent() {
    let s = spec(&[
        ("demand", PROJ),
        (
            "price",
            "{ source: empirical, measure: other.price, time_dimension: other.day, fit_only_when: listed }",
        ),
        (
            "receipts",
            "{ source: forecast, measure: pos.due, time_dimension: pos.day, spread: { relative: 0.1 } }",
        ),
    ]);
    let future: Vec<_> = (0..14)
        .map(|k| (day(-k), if k % 3 == 0 { 5.0 } else { 0.0 }))
        .collect();
    let fake = Fake::default()
        .with("sales.units", None, "A", daily(70, 0, |k| demand(k) - 19.0))
        .with("other.price", None, "A", daily(70, 0, |k| k as f64))
        .with(
            "other.price",
            Some("listed"),
            "A",
            daily(70, 0, |k| k as f64),
        )
        .with("pos.due", None, "A", future);
    let mut b = built(&s, &["A"], &fake).await.unwrap();
    let n = &b.1.inputs;
    assert!(n["demand"].fitted_without_censoring && n["demand"].independent);
    assert!(!n["price"].fitted_without_censoring);
    assert!(n["receipts"].declared_spread && n["receipts"].independent);
    assert!(!n["receipts"].fitted_without_censoring && n["receipts"].group.is_none());
    assert_eq!(
        n["demand"].negative_draws, None,
        "unknown until the run has sampled"
    );
    paths(&b, &["A"], s.seed);
    b.1.settle(false);
    let json = b.1.to_json();
    assert!(
        json["demand"]["negative_draws"].as_u64().unwrap() > 0,
        "{json}"
    );
    assert_eq!(json["price"]["negative_draws"], 0);
}

#[tokio::test]
async fn entities_in_a_group_share_dates_and_an_added_entity_keeps_paths() {
    let s = spec(&[
        ("demand", PROJ),
        (
            "idx",
            "{ source: empirical, measure: sales.idx, time_dimension: sales.day }",
        ),
    ]);
    let mut fake = Fake::default();
    for (e, base) in [("A", 0.0), ("B", 100.0), ("C", 200.0)] {
        fake = fake
            .with(
                "sales.units",
                None,
                e,
                daily(70, 0, |k| demand(k) + base / 10.0),
            )
            .with("sales.idx", None, e, daily(70, 0, move |k| base + k as f64));
    }
    let two = built(&s, &["A", "B"], &fake).await.unwrap();
    let p2 = paths(&two, &["A", "B"], s.seed);
    // Rows are scenario-major, entity-minor: A, B per scenario.
    for pair in p2["idx"].chunks(2) {
        let b_dates: Vec<f64> = pair[1].iter().map(|v| v - 100.0).collect();
        assert_eq!(pair[0], b_dates, "A and B draw the same dates");
    }
    let three = built(&s, &["A", "B", "C"], &fake).await.unwrap();
    let p3 = paths(&three, &["A", "B", "C"], s.seed);
    for input in ["demand", "idx"] {
        let old: Vec<_> = p2[input].chunks(2).map(|c| c.to_vec()).collect();
        let new: Vec<_> = p3[input].chunks(3).map(|c| c[..2].to_vec()).collect();
        assert_eq!(old, new, "{input}: adding C moved A or B");
    }
}

/// DE-25: a warehouse's error text (its host, its SQL, its relation names) is logged, not
/// stored: the refusal names the input and the measure it read.
#[tokio::test]
async fn a_failed_series_read_stores_no_warehouse_text() {
    let s = spec(&[("demand", PROJ)]);
    let fake = Fake {
        fail: Some(
            "Code: 60. DB::Exception: Table secret_db.orders doesn't exist (10.0.0.7)".into(),
        ),
        ..Fake::default()
    };
    let e = input_err(built(&s, &["A"], &fake).await);
    assert_eq!(e.input, "demand");
    assert!(e.why.contains("sales.units"), "{}", e.why);
    for raw in ["secret_db", "10.0.0.7", "DB::Exception"] {
        assert!(!e.why.contains(raw), "{}", e.why);
    }
}
