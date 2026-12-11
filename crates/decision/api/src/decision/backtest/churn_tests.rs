//! Backtest entity churn (ruling B14): a new entity, one under the fit floor and one with
//! no actuals in the window are skipped and listed; the rest are backtested.

use crate::decision::inputs::SeriesQuery;
use std::collections::BTreeMap;

use async_trait::async_trait;
use chrono::{Duration, NaiveDate, NaiveDateTime};
use oxy_decision::step::{Detail, StepRecord};
use oxy_decision::{DecisionSpec, EvaluateResult, Frame, parse};
use oxy_decision_wire::window::DecisionWindow;
use serde_json::json;

use super::super::inputs::SeriesReader;
use super::{compare, prepare};

type Rows = BTreeMap<String, Vec<(NaiveDateTime, f64)>>;

/// Days from 1 September 2026 (negative: before it).
fn at(d: i64) -> NaiveDateTime {
    let first = NaiveDate::from_ymd_opt(2026, 9, 1).unwrap();
    first.and_hms_opt(0, 0, 0).unwrap() + Duration::days(d)
}

/// Per measure, per entity, daily rows.
#[derive(Default)]
struct Reader(BTreeMap<String, Rows>);

impl Reader {
    /// `measure` for `entity` on each day of `days` (from 1 September): 1 to 7 by weekday.
    fn with(mut self, measure: &str, entity: &str, days: std::ops::Range<i64>) -> Self {
        let rows = days
            .map(|d| (at(d), 1.0 + d.rem_euclid(7) as f64))
            .collect();
        let m = self.0.entry(measure.into()).or_default();
        m.insert(entity.into(), rows);
        self
    }
}

#[async_trait]
impl SeriesReader for Reader {
    async fn series(&self, q: SeriesQuery<'_>) -> Result<Rows, String> {
        let SeriesQuery {
            measure,
            time_dimension: _,
            entity_key: _,
            granularity: _,
            period: (start, end),
            filter: _,
        } = q;
        Ok((self.0.get(measure).into_iter().flatten())
            .map(|(k, rows)| {
                let kept = rows.iter().filter(|(t, _)| *t >= start && *t < end);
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
        Ok(BTreeMap::new())
    }
}

const SPEC: &str = r#"
name: restock
module: functions/restock.decision.ts
entities: { topic: skus, key: sku }
horizon: { step: day, length: 14 }
scenarios: 50
seed: 7
inputs:
  demand: { source: projection, measure: sales.units, time_dimension: day }
state: { stock: number }
policies: [{ export: p }]
parameters:
  ship_qty: { type: int, min: 0, max: 8, default: 0 }
outputs: [sold]
metrics:
  lost: { sum: "sold" }
goal: { minimize: "p50(lost)" }
backtest: { time_dimension: day, compare: { sold: sales.sold } }
"#;

/// 1–10 September.
fn window() -> DecisionWindow {
    DecisionWindow {
        start: "2026-09-01".into(),
        end: "2026-09-11".into(),
    }
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

/// `KEPT` has 70 days of history and the window; `NEW` opens on 3 September; `YOUNG` on
/// 12 August (20 days, under the floor of 56); `GONE` closed on 20 August.
fn churned() -> Reader {
    Reader::default()
        .with("sales.units", "KEPT", -70..10)
        .with("sales.sold", "KEPT", 0..10)
        .with("sales.units", "NEW", 2..10)
        .with("sales.sold", "NEW", 2..10)
        .with("sales.units", "YOUNG", -20..10)
        .with("sales.sold", "YOUNG", 0..10)
        .with("sales.units", "GONE", -70..-11)
}

fn replay(entities: usize, steps: usize) -> EvaluateResult {
    let mut outputs = Frame::new(entities);
    outputs.insert("sold", vec![1.0; entities]).unwrap();
    let step = |t| StepRecord {
        t,
        state_before: Frame::new(entities),
        inputs: Frame::new(entities),
        actions: Frame::new(entities),
        outputs: outputs.clone(),
        state_after: Frame::new(entities),
    };
    EvaluateResult {
        candidates: vec![],
        detail: Some(vec![Detail {
            steps: (0..steps).map(step).collect(),
        }]),
        detail_rows: None,
        partial: None,
        causal_floor_hits: BTreeMap::new(),
    }
}

#[tokio::test]
async fn backtest_skips_and_lists_churned_entities() {
    let mut spec: DecisionSpec = parse(SPEC).unwrap();
    let all = names(&["GONE", "KEPT", "NEW", "YOUNG"]);
    let (built, plan) = prepare(&churned(), &mut spec, &all, &window())
        .await
        .expect("one entity is left to backtest");
    assert_eq!(plan.entities, names(&["KEPT"]), "only KEPT is replayed");
    assert!(
        built.0.contains_key("demand"),
        "the replay's inputs are built"
    );
    assert_eq!(
        plan.actuals.inputs["demand"].keys().collect::<Vec<_>>(),
        ["KEPT"]
    );
    let reasons: Vec<(&str, &str)> = (plan.skipped.iter())
        .map(|s| (s.entity.as_str(), s.reason))
        .collect();
    assert_eq!(
        reasons,
        [
            ("GONE", "no_actuals"),
            ("NEW", "new"),
            ("YOUNG", "under_fit_floor")
        ]
    );
    let detail = |e: &str| &plan.skipped.iter().find(|s| s.entity == e).unwrap().detail;
    assert!(
        detail("GONE").contains("`sales.units`"),
        "{}",
        detail("GONE")
    );
    assert!(detail("NEW").contains("no row"), "{}", detail("NEW"));
    assert!(
        detail("YOUNG").contains("20 bucket(s)"),
        "{}",
        detail("YOUNG")
    );

    let report = compare::report(&plan, &spec, &replay(1, 10)).expect("a whole replay");
    let rows = report["per_entity"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{report}");
    assert_eq!(
        (&rows[0]["entity"], &rows[0]["actual"]),
        (&json!("KEPT"), &json!(34.0))
    );
    assert_eq!(report["total"][0]["actual"], json!(34.0));
    assert_eq!(report["skipped"].as_array().unwrap().len(), 3, "{report}");
    assert_eq!(
        report["skipped"][1],
        json!({ "entity": "NEW", "reason": "new", "detail": detail("NEW") })
    );
}

#[tokio::test]
async fn backtest_with_every_entity_skipped_is_refused() {
    let mut spec: DecisionSpec = parse(SPEC).unwrap();
    let all = names(&["GONE", "NEW", "YOUNG"]);
    let e = prepare(&churned(), &mut spec, &all, &window())
        .await
        .err()
        .expect("refused")
        .to_string();
    assert!(e.contains("no entity is left to backtest"), "{e}");
    // Review M2: `run.error` stays visible to a narrowed caller, so it counts by reason and
    // names no entity.
    for count in ["1 new", "1 under_fit_floor", "1 no_actuals"] {
        assert!(e.contains(count), "{count}: {e}");
    }
    for entity in ["GONE", "NEW", "YOUNG"] {
        assert!(!e.contains(entity), "{entity} named: {e}");
    }
}
