use super::*;

fn t(u: &str, d: i64, v: f64) -> (String, i64, f64) {
    (u.to_string(), d, v)
}

fn sorted(mut v: Vec<(String, i64, f64)>) -> Vec<(String, i64, f64)> {
    v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    v
}

#[test]
fn each_unit_gains_its_value_a_year_back_over_the_periods_both_exist() {
    // Periods 0..=4 at a shift of 2: the copy of period 0 lands on 2, so both
    // keep 2..=4 only.
    let rows = (0..5).map(|d| t("a", d, d as f64 * 10.0)).collect();
    let got = sorted(with_prior_year(rows, 2));
    let copy = prior_year_name("a");
    assert_eq!(
        got,
        vec![
            t("a", 2, 20.0),
            t("a", 3, 30.0),
            t("a", 4, 40.0),
            t(&copy, 2, 0.0),
            t(&copy, 3, 10.0),
            t(&copy, 4, 20.0),
        ]
    );
}

#[test]
fn a_history_shorter_than_a_year_has_nothing_to_compare_with() {
    let rows = (0..3).map(|d| t("a", d, 1.0)).collect();
    assert!(with_prior_year(rows, 5).is_empty());
}

#[test]
fn a_unit_dropped_as_sparse_takes_its_year_earlier_copy_with_it() {
    // `b` holds 2 of 6 periods; its copy is dense. Without pairing the copy would
    // stay as a control with no unit of its own.
    let mut rows = Vec::new();
    for d in 0..6 {
        rows.push(t("a", d, 1.0));
        rows.push(t(&prior_year_name("a"), d, 1.0));
        rows.push(t(&prior_year_name("b"), d, 1.0));
    }
    rows.push(t("b", 0, 1.0));
    rows.push(t("b", 1, 1.0));
    let (panel, dropped) = thinned_in_pairs(rows, 0.8);
    let kept: Vec<&str> = panel.units().iter().map(String::as_str).collect();
    assert_eq!(kept, vec!["a", "a (a year earlier)"]);
    let gone: Vec<&str> = dropped.iter().map(|d| d.unit.as_str()).collect();
    assert_eq!(gone, vec!["b", "b (a year earlier)"]);
    assert!(dropped[1].reason.contains("`b`"), "{}", dropped[1].reason);
}

// ── through `fetch_panel` ──

use crate::experiment::panel::{HistoryBounds, PanelOutcome, PanelRequest, fetch_panel};
use oxy_airlayer_compat::SemanticLayer;
use oxy_airlayer_compat::engine::metric_tree_ops::QueryExecutor;
use oxy_airlayer_compat::engine::query::QueryRequest;
use serde_json::{Map, Value, json};

const STORE_DAYS: &str = r#"
name: store_days
datasource: warehouse
table: store_days
entities:
  - name: store
    type: primary
    key: store_id
dimensions:
  - name: business_date
    type: date
    expr: business_date
  - name: store_id
    type: string
    expr: store_id
measures:
  - name: revenue
    type: sum
    expr: revenue
"#;

fn layer() -> SemanticLayer {
    let view = oxy_airlayer_compat::parse_view_yaml(STORE_DAYS).expect("view parses");
    SemanticLayer::new(vec![view], None)
}

fn request(prior_year: Option<i64>, unit_floor: Option<f64>) -> PanelRequest {
    PanelRequest {
        entity: "store".to_string(),
        measure: "store_days.revenue".to_string(),
        time_dimension: None,
        grain: oxy_experiment::Grain::Day,
        timezone: None,
        history: HistoryBounds {
            from: None,
            to_exclusive: chrono::NaiveDate::from_ymd_opt(2027, 1, 1).unwrap(),
        },
        membership: None,
        restrict_to: None,
        unit_floor,
        prior_year,
        filters: vec![],
    }
}

/// `days` consecutive days of `store` from 2025-01-01, each worth its index.
fn rows(store: &str, days: i64) -> Vec<Map<String, Value>> {
    let start = chrono::NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
    (0..days)
        .map(|i| {
            json!({
                "store_days__store_id": store,
                "store_days__business_date__day": (start + chrono::Duration::days(i)).to_string(),
                "store_days__revenue": i as f64,
            })
            .as_object()
            .unwrap()
            .clone()
        })
        .collect()
}

fn executor(rows: Vec<Map<String, Value>>) -> Box<QueryExecutor> {
    Box::new(move |_req: &QueryRequest| Ok(rows.clone()))
}

#[test]
fn a_prior_year_read_adds_each_stores_year_earlier_series() {
    let exec = executor(rows("bondi", 400));
    let out = fetch_panel(&layer(), &*exec, &request(Some(364), None)).expect("outcome");
    let PanelOutcome::Panel(m) = out else {
        panic!("a plain panel, got {out:?}");
    };
    assert_eq!(m.units().to_vec(), vec!["bondi", "bondi (a year earlier)"]);
    assert_eq!(m.n_days(), 400 - 364);
}

#[test]
fn a_prior_year_read_with_a_unit_floor_is_thinned_in_pairs() {
    let mut all = rows("bondi", 400);
    all.extend(rows("newtown", 380)); // its last 16 days, of the 36 the pairs share
    let exec = executor(all);
    let out = fetch_panel(&layer(), &*exec, &request(Some(364), Some(0.9))).expect("outcome");
    let PanelOutcome::Thinned { panel, dropped } = out else {
        panic!("a floor thins the panel, got {out:?}");
    };
    assert_eq!(
        panel.units().to_vec(),
        vec!["bondi", "bondi (a year earlier)"]
    );
    let gone: Vec<&str> = dropped.iter().map(|d| d.unit.as_str()).collect();
    assert_eq!(gone, vec!["newtown", "newtown (a year earlier)"]);
}

#[test]
fn less_than_a_year_of_history_is_refused_as_a_value() {
    let exec = executor(rows("bondi", 300));
    let out = fetch_panel(&layer(), &*exec, &request(Some(364), None)).expect("outcome");
    let PanelOutcome::Refused { reason } = out else {
        panic!("a refusal, got {out:?}");
    };
    assert!(reason.contains("a year"), "{reason}");
}

// ── the estimate it feeds ──

/// Every store gets the change on one day, in a season that lifts sales from that
/// same week every year. Read against no one, the season is the effect; read
/// against each store's year earlier, only the change is.
#[test]
fn against_the_year_before_a_seasonal_lift_is_not_read_as_the_effect() {
    use oxy_airlayer_compat::engine::experiment::estimate;
    use oxy_experiment::config::{Assignment as Assigned, Comparison};

    let mut cfg = oxy_experiment::config::parse(crate::experiment::estimate::testdata::CONFIG_YAML)
        .expect("config parses");
    cfg.design.assignment = Assigned::Observed;
    cfg.design.comparison = Comparison::PriorYear;
    cfg.design.pre_days = Some(28);
    cfg.design.post_days = Some(28);
    cfg.design.anticipation_days = 0;
    cfg.design.washout_days = 0;
    let stores = ["s01", "s02", "s03", "s04", "s05", "s06"];
    cfg.design.waves[0].units = stores.iter().map(|s| s.to_string()).collect();
    let switch = cfg.design.grain.ordinal_of(cfg.design.waves[0].switch_on);

    let (season, effect) = (20.0, 5.0);
    let mut triples = Vec::new();
    for (i, s) in stores.iter().enumerate() {
        for d in (switch - 364 - 120)..(switch + 60) {
            let in_season = (d - switch).rem_euclid(364) < 90;
            let this_year = d >= switch;
            let wobble = ((d * 7 + i as i64 * 13) % 5) as f64 * 0.3;
            let v = 100.0
                + 10.0 * i as f64
                + if in_season { season } else { 0.0 }
                + if this_year { effect } else { 0.0 }
                + wobble;
            triples.push((s.to_string(), d, v));
        }
    }
    let panel = PanelMatrix::from_triples(with_prior_year(triples, cfg.design.grain.year_back()));
    let units = crate::experiment::estimate::plan::assignment_units(&cfg, &[]);
    assert!(
        units.contains(&"s01 (a year earlier)".to_string()),
        "{units:?}"
    );
    let design = crate::experiment::assignment::to_engine_design(&cfg, &units);
    let r = estimate(&panel, &design, 1);
    assert!(r.refusal.is_none(), "{:?}", r.refusal);
    assert!(
        (r.estimate - effect).abs() < 1.0,
        "read {} against a true {effect}",
        r.estimate
    );
    assert_eq!((r.n_treated, r.n_control), (6, 6));
}
