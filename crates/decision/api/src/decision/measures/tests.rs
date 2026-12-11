use oxy_airlayer_compat::SemanticLayer;
use oxy_airlayer_compat::schema::parser::SchemaParser;
use oxy_decision::Frame;
use oxy_decision::frame::BatchShape;
use oxy_decision::metrics::MetricStep;
use oxy_decision::rows::{CellTotals, RowSinks};
use oxy_decision::spec::{self, DecisionSpec};

use super::MeasureRows;

const ADS: &str = r#"
name: ads
table: analytics.ads
entities:
  - { name: sku, type: foreign, key: sku }
dimensions:
  - { name: channel, type: string, expr: channel }
  - { name: sku, type: string, expr: sku }
measures:
  - { name: spend, type: sum, expr: ad_spend }
  - name: brand_spend
    type: sum
    expr: ad_spend
    filters:
      - expr: "CASE WHEN channel_code = 1 THEN 'brand' ELSE 'other' END = 'brand'"
  - { name: avg_spend, type: average, expr: ad_spend }
  - { name: clicks, type: sum, expr: clicks }
  - name: cost_per_click
    type: number
    expr: "CAST({{ads.spend}} AS DOUBLE) / NULLIF({{ads.clicks}}, 0)"
  - { name: rows, type: count }
  - { name: sku_spend, type: sum, expr: "{{skus.list_price}}" }
"#;

const SKUS: &str = r#"
name: skus
table: analytics.skus
entities:
  - { name: sku, type: primary, key: sku }
dimensions:
  - { name: sku, type: string, expr: sku }
  - { name: list_price, type: number, expr: list_price }
"#;

fn layer() -> SemanticLayer {
    let p = SchemaParser::new();
    SemanticLayer::new(
        vec![
            p.parse_view_str(ADS, "ads").unwrap(),
            p.parse_view_str(SKUS, "skus").unwrap(),
        ],
        None,
    )
}

const SPEC: &str = r#"
name: ads
module: functions/ads.decision.ts
entities: { topic: ads, key: sku }
horizon: { step: day, length: 2 }
scenarios: 2
seed: 1
inputs: {}
state: {}
policies: [{ export: adsPolicy }]
parameters: { budget: { type: number, min: 0, max: 10, default: 1 } }
outputs: [spend, clicks, channel_code]
metrics: METRICS
goal: { minimize: "p50(ad_cost)" }
"#;

fn spec(metrics: &str) -> DecisionSpec {
    spec::parse(&SPEC.replace("METRICS", metrics)).unwrap()
}

fn build(metrics: &str) -> Result<Option<MeasureRows>, Vec<String>> {
    MeasureRows::build(&spec(metrics), &layer()).map_err(|e| e.problems)
}

/// 2 candidates × 2 scenarios × 2 entities. Row `r` spends `r + 1` and clicks 2; channel
/// code 1 (brand) on even rows.
const SHAPE: BatchShape = BatchShape {
    candidates: 2,
    scenarios: 2,
    entities: 2,
};

/// `steps` identical steps of the batch through the metrics' sink, then their totals.
fn run(metrics: &str, steps: usize) -> Result<CellTotals, String> {
    let rows = build(metrics)
        .map_err(|p| p.join("; "))?
        .expect("the spec has measure metrics");
    let n = SHAPE.rows();
    let mut outputs = Frame::new(n);
    let spend: Vec<f64> = (0..n).map(|r| r as f64 + 1.0).collect();
    outputs.insert("spend", spend).unwrap();
    outputs.insert("clicks", vec![2.0; n]).unwrap();
    let channel: Vec<f64> = (0..n).map(|r| f64::from(u8::from(r % 2 == 0))).collect();
    outputs.insert("channel_code", channel).unwrap();
    let empty = Frame::new(n);
    let mut sink = rows.open(SHAPE)?;
    for t in 0..steps {
        let step = MetricStep {
            t,
            shape: SHAPE,
            scenarios: &[0, 1],
            outputs: &outputs,
            state: &empty,
            actions: &empty,
            inputs: &empty,
            attributes: &empty,
            parameters: &empty,
            causal: &empty,
        };
        sink.step(&step)?;
    }
    sink.finish()
}

fn at(totals: &CellTotals, cell: (usize, usize), metric: &str) -> f64 {
    totals[&cell][metric]
}

#[test]
fn a_sum_measure_totals_each_cells_rows_over_every_step() {
    let t = run(
        "{ ad_cost: { measure: ads.spend, columns: { ad_spend: outputs.spend } } }",
        2,
    )
    .unwrap();
    // Cell (0, 0) holds rows 0 and 1 (spend 1 and 2), on both steps.
    assert_eq!(at(&t, (0, 0), "ad_cost"), 6.0);
    // Cell (1, 1) holds rows 6 and 7.
    assert_eq!(at(&t, (1, 1), "ad_cost"), 2.0 * (7.0 + 8.0));
}

#[test]
fn a_filter_with_a_case_and_strings_runs_as_written() {
    let t = run(
        "{ ad_cost: { measure: ads.brand_spend, columns: { ad_spend: spend } } }",
        1,
    )
    .unwrap();
    // Only each cell's even (brand) row counts.
    assert_eq!(at(&t, (0, 0), "ad_cost"), 1.0);
    assert_eq!(at(&t, (0, 1), "ad_cost"), 3.0);
}

#[test]
fn an_average_and_a_ratio_of_measures_are_taken_over_all_the_rows() {
    let t = run(
        "{ ad_cost: { measure: ads.avg_spend, columns: { ad_spend: spend } }, \
           cpc: { measure: ads.cost_per_click, columns: { ad_spend: spend } } }",
        2,
    )
    .unwrap();
    assert_eq!(at(&t, (0, 0), "ad_cost"), 1.5);
    // Spend (1 + 2) × 2 steps over clicks 2 × 2 rows × 2 steps.
    assert_eq!(at(&t, (0, 0), "cpc"), 6.0 / 8.0);
}

#[test]
fn a_count_counts_every_row_of_every_step() {
    let t = run("{ ad_cost: { measure: ads.rows } }", 3).unwrap();
    assert_eq!(at(&t, (1, 0), "ad_cost"), 6.0);
}

#[test]
fn a_column_the_simulation_lacks_fails_the_step_naming_it() {
    let err = run("{ ad_cost: { measure: ads.spend } }", 1).unwrap_err();
    assert!(
        err.contains("ad_spend") && err.contains("columns:"),
        "{err}"
    );
}

#[test]
fn a_measure_reading_another_view_is_refused_before_the_run() {
    let p = build("{ ad_cost: { measure: ads.sku_spend } }").unwrap_err();
    assert!(p[0].contains("skus"), "{p:?}");
}

#[test]
fn an_unknown_measure_is_refused_before_the_run() {
    let p = build("{ ad_cost: { measure: ads.nope } }").unwrap_err();
    assert!(p[0].contains("ads.nope"), "{p:?}");
}

#[test]
fn mapping_a_column_the_measure_does_not_read_is_refused() {
    let p = build("{ ad_cost: { measure: ads.spend, columns: { clicks: clicks } } }").unwrap_err();
    assert!(p[0].contains("clicks"), "{p:?}");
}

#[test]
fn a_column_mapped_two_ways_is_refused() {
    let p = build(
        "{ ad_cost: { measure: ads.spend, columns: { ad_spend: spend } }, \
           other: { measure: ads.avg_spend, columns: { ad_spend: clicks } } }",
    )
    .unwrap_err();
    assert!(p[0].contains("ad_spend"), "{p:?}");
}

#[test]
fn a_spec_without_measure_metrics_needs_no_rows() {
    assert!(build(r#"{ ad_cost: { sum: "spend" } }"#).unwrap().is_none());
}

const SPEND: &str = "{ ad_cost: { measure: ads.spend, columns: { ad_spend: outputs.spend } } }";

/// One raw column, plus the candidate and scenario keys.
#[test]
fn a_rows_sink_columns_count_the_keys_and_each_raw_column() {
    let rows = build(SPEND).unwrap().unwrap();
    assert_eq!(rows.columns_per_row_step(), 3);
}

/// A batch's DuckDB holds at most the run's share and spills the rest to disk, so its rows
/// cannot outgrow the run's process.
#[test]
fn a_batchs_duckdb_is_held_to_its_memory_limit_and_spills_to_disk() {
    let rows = build(SPEND)
        .unwrap()
        .unwrap()
        .with_memory_limit(Some(64 * 1024 * 1024));
    let sink = super::sink::DuckDbSink::open(&rows, SHAPE).unwrap();
    assert_eq!(sink.setting("memory_limit"), "64.0 MiB");
    let temp = sink.setting("temp_directory");
    assert!(!temp.is_empty(), "a temp directory to spill to");
    // Without a limit: DuckDB's own default.
    let rows = build(SPEND).unwrap().unwrap();
    let sink = super::sink::DuckDbSink::open(&rows, SHAPE).unwrap();
    assert_ne!(sink.setting("memory_limit"), "64.0 MiB");
}

/// A limit changes nothing a measure reads: the totals match an unlimited sink's.
#[test]
fn a_memory_limited_sink_totals_the_same() {
    let unlimited = run(SPEND, 3).unwrap();
    let rows = build(SPEND)
        .unwrap()
        .unwrap()
        .with_memory_limit(Some(16 * 1024 * 1024));
    let n = SHAPE.rows();
    let mut outputs = Frame::new(n);
    outputs
        .insert("spend", (0..n).map(|r| r as f64 + 1.0).collect())
        .unwrap();
    outputs.insert("clicks", vec![2.0; n]).unwrap();
    outputs.insert("channel_code", vec![0.0; n]).unwrap();
    let empty = Frame::new(n);
    let mut sink = rows.open(SHAPE).unwrap();
    for t in 0..3 {
        sink.step(&MetricStep {
            t,
            shape: SHAPE,
            scenarios: &[0, 1],
            outputs: &outputs,
            state: &empty,
            actions: &empty,
            inputs: &empty,
            attributes: &empty,
            parameters: &empty,
            causal: &empty,
        })
        .unwrap();
    }
    assert_eq!(sink.finish().unwrap(), unlimited);
}
