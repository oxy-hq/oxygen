//! The production semantic reader over a fake metric-tree runner, and the module runner stub.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::NaiveDate;
use oxy_airdynamic::grain::{Grain, grain_of, to_step};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::control::ModuleBuild;
use oxy_airdynamic::ports::module::{ModuleCall, WorldContext, WorldModuleRunner};
use oxy_airdynamic::ports::semantic::{Column, RowQuery, SemanticReader, StageRows};
use oxy_airdynamic_wire::world::{GrainDef, Step, parse_world};
use oxy_airlayer_compat::engine::metric_tree_ops::{
    BenchmarkStatistic, ExplainConfig, ExplainResult, OpportunityResult,
};
use oxy_airlayer_compat::engine::query::{QueryFilter, QueryRequest};
use oxy_airlayer_compat::{
    DatabaseConfig, GroupedRows, MetricTreeRunner, MetricTreeRunnerError, SemanticLayer,
};
use oxy_api_airdynamic::{HostModuleRunner, SemanticStageReader};
use oxy_surface_core::decision_ports::WorkspaceSemantics;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

const WS: Uuid = Uuid::from_u128(0xA1);

const VIEW: &str = "name: sales
table: sales
dimensions:
  - name: store
    type: string
    expr: store
  - name: region
    type: string
    expr: region
  - name: date
    type: date
    expr: date
measures:
  - name: units
    type: sum
    expr: units
  - name: revenue
    type: sum
    expr: revenue
";

type Row = (Vec<Option<&'static str>>, Option<f64>);

/// Answers each grouped read by its first measure, and records what it was asked.
struct FakeRunner {
    layer: SemanticLayer,
    answers: HashMap<String, GroupedRows>,
    asked: Mutex<Vec<(QueryRequest, Vec<String>, Option<String>)>>,
}

fn grouped(rows: Vec<Row>, truncated: bool) -> GroupedRows {
    let rows = (rows.into_iter())
        .map(|(k, v)| (k.into_iter().map(|s| s.map(String::from)).collect(), v))
        .collect();
    GroupedRows { rows, truncated }
}

fn runner(answers: Vec<(&str, GroupedRows)>) -> Arc<FakeRunner> {
    let layer = oxy_airlayer_compat::build_layer_from_yaml(&[VIEW], &[] as &[&str]).unwrap();
    Arc::new(FakeRunner {
        layer,
        answers: (answers.into_iter())
            .map(|(m, g)| (m.to_string(), g))
            .collect(),
        asked: Mutex::new(Vec::new()),
    })
}

fn unsupported<T>() -> Result<T, MetricTreeRunnerError> {
    Err(MetricTreeRunnerError::Op("not in this fake".into()))
}

#[async_trait]
impl MetricTreeRunner for FakeRunner {
    async fn load_layer(&self) -> Result<SemanticLayer, MetricTreeRunnerError> {
        Ok(self.layer.clone())
    }
    async fn list_databases(&self) -> Vec<DatabaseConfig> {
        Vec::new()
    }
    async fn run_explain(
        &self,
        _: String,
        _: String,
        _: (String, String),
        _: (String, String),
        _: Vec<QueryFilter>,
        _: ExplainConfig,
    ) -> Result<ExplainResult, MetricTreeRunnerError> {
        // bca: suppress(nargs) -- the MetricTreeRunner trait fixes this signature
        unsupported()
    }
    async fn run_opportunity(
        &self,
        _: String,
        _: String,
        _: (String, String),
        _: BenchmarkStatistic,
    ) -> Result<OpportunityResult, MetricTreeRunnerError> {
        unsupported()
    }
    async fn get_dimension_values(
        &self,
        _: String,
        _: String,
        _: u32,
    ) -> Result<Vec<String>, MetricTreeRunnerError> {
        unsupported()
    }
    async fn run_time_series(
        &self,
        _: String,
        _: String,
        _: String,
        _: (String, String),
        _: Vec<QueryFilter>,
        _: Option<String>,
    ) -> Result<Vec<(String, f64)>, MetricTreeRunnerError> {
        // bca: suppress(nargs) -- the MetricTreeRunner trait fixes this signature
        unsupported()
    }
    async fn run_query_grouped_checked(
        &self,
        request: QueryRequest,
        keys: Vec<String>,
        timezone: Option<String>,
    ) -> Result<GroupedRows, MetricTreeRunnerError> {
        let measure = request.measures[0].clone();
        self.asked.lock().unwrap().push((request, keys, timezone));
        Ok(self.answers.get(&measure).cloned().unwrap_or_default())
    }
}

struct FakeSemantics(Arc<FakeRunner>);

#[async_trait]
impl WorkspaceSemantics for FakeSemantics {
    async fn system_runner(
        &self,
        _: &DatabaseConnection,
        _: Uuid,
    ) -> Result<Arc<dyn MetricTreeRunner>, String> {
        Ok(self.0.clone())
    }
}

fn reader(r: &Arc<FakeRunner>) -> SemanticStageReader {
    SemanticStageReader::new(
        DatabaseConnection::default(),
        Arc::new(FakeSemantics(r.clone())),
    )
}

fn grain_def(timezone: Option<&str>) -> GrainDef {
    grain_at(Step::Day, timezone)
}

fn grain_at(step: Step, timezone: Option<&str>) -> GrainDef {
    GrainDef {
        entity: "sales.store".into(),
        time: "sales.date".into(),
        step,
        timezone: timezone.map(String::from),
    }
}

/// The step of a local calendar day.
fn day(g: &Grain, y: i32, m: u32, d: u32) -> i64 {
    let local = NaiveDate::from_ymd_opt(y, m, d)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap();
    let utc = local.and_local_timezone(g.tz).earliest().unwrap();
    to_step(g, utc.timestamp_micros())
}

fn query(grain: GrainDef, measures: &[&str], from: i64, to: i64) -> RowQuery {
    RowQuery {
        workspace_id: WS,
        revision: Arc::from("rev-1"),
        grain,
        measures: measures.iter().map(|m| m.to_string()).collect(),
        from,
        to,
    }
}

fn arcs(v: &[&str]) -> Vec<Arc<str>> {
    v.iter().map(|s| Arc::from(*s)).collect()
}

#[tokio::test]
async fn stage_rows_are_sorted_and_keyed_by_step() {
    let units = vec![
        (vec![Some("B"), Some("2026-01-11")], Some(2.0)),
        (vec![Some("A"), Some("2026-01-12 00:00:00")], Some(3.0)),
        (vec![Some("A"), Some("2026-01-10")], Some(1.0)),
        (vec![Some("B"), Some("2026-01-10")], Some(4.0)),
        // Padding the runner did not trim: outside [from, to], dropped.
        (vec![Some("A"), Some("2026-01-13")], Some(9.0)),
    ];
    let revenue = vec![(vec![Some("A"), Some("2026-01-10")], Some(10.0))];
    // An entity seen under several values pools by the one most of its rows carry.
    let regions = vec![
        (vec![Some("A"), Some("east")], Some(2.0)),
        (vec![Some("A"), Some("west")], Some(5.0)),
        (vec![Some("B"), Some("east")], Some(1.0)),
    ];
    let r = runner(vec![
        ("sales.units", grouped(units, false)),
        ("sales.revenue", grouped(revenue, false)),
        ("sales.__oxy_row_count", grouped(regions, false)),
    ]);
    let g = grain_of(&grain_def(None)).unwrap();
    let (from, to) = (day(&g, 2026, 1, 10), day(&g, 2026, 1, 12));
    let measures = ["sales.units", "sales.region", "sales.revenue"];
    let got = (reader(&r)
        .rows(&query(grain_def(None), &measures, from, to))
        .await)
        .unwrap();
    got.check_shape().unwrap();
    let want = StageRows {
        entity: arcs(&["A", "A", "B", "B"]),
        t: vec![from, to, from, from + 1],
        columns: BTreeMap::from([
            (
                "sales.units".to_string(),
                Column::F64(vec![Some(1.0), Some(3.0), Some(4.0), Some(2.0)]),
            ),
            (
                "sales.revenue".to_string(),
                Column::F64(vec![Some(10.0), None, None, None]),
            ),
            (
                "sales.region".to_string(),
                Column::Str(vec![
                    Some(Arc::from("west")),
                    Some(Arc::from("west")),
                    Some(Arc::from("east")),
                    Some(Arc::from("east")),
                ]),
            ),
        ]),
    };
    assert_eq!(got, want);

    let asked = r.asked.lock().unwrap();
    let (units_req, units_keys, tz) = &asked[0];
    assert_eq!(units_keys, &["sales.store", "sales.date.day"]);
    assert_eq!(*tz, None);
    let json = serde_json::to_value(units_req).unwrap();
    assert_eq!(
        json["limit"],
        serde_json::json!(oxy_airlayer_compat::engine::UNBOUNDED_QUERY_LIMIT)
    );
    assert_eq!(json["dimensions"], serde_json::json!(["sales.store"]));
    let td = &json["time_dimensions"][0];
    assert_eq!(td["dimension"], "sales.date");
    assert_eq!(td["granularity"], "day");
    assert_eq!(
        td["date_range"],
        serde_json::json!(["2026-01-10", "2026-01-14"])
    );
    assert_eq!(json["filters"][0]["member"], "sales.store");
    let (attr_req, attr_keys, _) = &asked[1];
    assert_eq!(attr_keys, &["sales.store", "sales.region"]);
    assert_eq!(
        serde_json::to_value(attr_req).unwrap()["limit"],
        serde_json::json!(oxy_airlayer_compat::engine::UNBOUNDED_QUERY_LIMIT)
    );
}

#[tokio::test]
async fn a_duplicate_bucket_refuses() {
    let units = vec![
        (vec![Some("A"), Some("2026-01-10")], Some(1.0)),
        (vec![Some("A"), Some("2026-01-10 00:00:00")], Some(2.0)),
    ];
    let r = runner(vec![("sales.units", grouped(units, false))]);
    let g = grain_of(&grain_def(None)).unwrap();
    let d = day(&g, 2026, 1, 10);
    let err = reader(&r)
        .rows(&query(grain_def(None), &["sales.units"], d, d))
        .await
        .unwrap_err();
    assert!(matches!(err, PortError::Unavailable(_)), "{err:?}");
}

#[tokio::test]
async fn local_buckets_are_not_utc() {
    let la = Some("America/Los_Angeles");
    let units = vec![
        (vec![Some("A"), Some("2026-03-08 00:00:00")], Some(1.0)),
        (vec![Some("A"), Some("2026-01-15T00:00:00")], Some(2.0)),
    ];
    let r = runner(vec![("sales.units", grouped(units, false))]);
    let g = grain_of(&grain_def(la)).unwrap();
    let (jan15, mar8) = (day(&g, 2026, 1, 15), day(&g, 2026, 3, 8));
    let got = reader(&r)
        .rows(&query(grain_def(la), &["sales.units"], jan15 - 1, mar8))
        .await
        .unwrap();
    assert_eq!(got.t, vec![jan15, mar8], "the 15th, not the 14th");
    assert_eq!(
        got.columns["sales.units"],
        Column::F64(vec![Some(2.0), Some(1.0)])
    );
    let asked = r.asked.lock().unwrap();
    assert_eq!(asked[0].2.as_deref(), la, "buckets in the stage's timezone");
    let json = serde_json::to_value(&asked[0].0).unwrap();
    assert_eq!(
        json["time_dimensions"][0]["date_range"],
        serde_json::json!(["2026-01-14", "2026-03-10"]),
        "the local days of the window, through the next step's"
    );
}

#[tokio::test]
async fn a_bucket_at_a_skipped_midnight_keeps_its_day() {
    // Chile springs forward at local midnight: 2026-09-06 00:00 never happens.
    let cl = Some("America/Santiago");
    let units = vec![(vec![Some("A"), Some("2026-09-06 00:00:00")], Some(1.0))];
    let r = runner(vec![("sales.units", grouped(units, false))]);
    let g = grain_of(&grain_def(cl)).unwrap();
    let d = day(&g, 2026, 9, 6);
    let got = reader(&r)
        .rows(&query(grain_def(cl), &["sales.units"], d, d))
        .await
        .unwrap();
    assert_eq!(got.t, vec![d]);
}

#[tokio::test]
async fn an_hour_window_ending_mid_day_reads_its_last_hours() {
    let hour = grain_at(Step::Hour, None);
    let g = grain_of(&hour).unwrap();
    let midnight = day(&g, 2026, 1, 10) - 12; // `day` reads local noon
    let units = vec![
        (vec![Some("A"), Some("2026-01-10 08:00:00")], Some(8.0)),
        (vec![Some("A"), Some("2026-01-10 10:00:00")], Some(10.0)),
        (vec![Some("A"), Some("2026-01-10 11:00:00")], Some(11.0)),
    ];
    let r = runner(vec![("sales.units", grouped(units, false))]);
    let (from, to) = (midnight, midnight + 10);
    let got = reader(&r)
        .rows(&query(hour, &["sales.units"], from, to))
        .await
        .unwrap();
    assert_eq!(
        got.t,
        vec![midnight + 8, midnight + 10],
        "11:00 is past the window"
    );
    let asked = r.asked.lock().unwrap();
    assert_eq!(asked[0].1[1], "sales.date.hour");
    let json = serde_json::to_value(&asked[0].0).unwrap();
    assert_eq!(
        json["time_dimensions"][0]["date_range"],
        serde_json::json!(["2026-01-10", "2026-01-11"]),
        "`col <= '2026-01-10'` would stop at midnight and drop 01:00-10:00"
    );
}

#[tokio::test]
async fn a_value_beats_null_on_a_tied_count() {
    let regions = vec![
        (vec![Some("A"), None], Some(3.0)),
        (vec![Some("A"), Some("west")], Some(3.0)),
    ];
    let units = vec![(vec![Some("A"), Some("2026-01-10")], Some(1.0))];
    let r = runner(vec![
        ("sales.units", grouped(units, false)),
        ("sales.__oxy_row_count", grouped(regions, false)),
    ]);
    let g = grain_of(&grain_def(None)).unwrap();
    let d = day(&g, 2026, 1, 10);
    let got = reader(&r)
        .rows(&query(
            grain_def(None),
            &["sales.units", "sales.region"],
            d,
            d,
        ))
        .await
        .unwrap();
    assert_eq!(
        got.columns["sales.region"],
        Column::Str(vec![Some(Arc::from("west"))])
    );
}

#[tokio::test]
async fn truncated_read_refuses() {
    let units = vec![(vec![Some("A"), Some("2026-01-10")], Some(1.0))];
    let r = runner(vec![("sales.units", grouped(units, true))]);
    let g = grain_of(&grain_def(None)).unwrap();
    let d = day(&g, 2026, 1, 10);
    let err = reader(&r)
        .rows(&query(grain_def(None), &["sales.units"], d, d))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, PortError::Unavailable(m) if m == "truncated"),
        "{err:?}"
    );
}

#[tokio::test]
async fn null_measure_is_none_not_zero() {
    let units = vec![(vec![Some("A"), Some("2026-01-10")], None)];
    let r = runner(vec![("sales.units", grouped(units, false))]);
    let g = grain_of(&grain_def(None)).unwrap();
    let d = day(&g, 2026, 1, 10);
    let got = reader(&r)
        .rows(&query(grain_def(None), &["sales.units"], d, d))
        .await
        .unwrap();
    assert_eq!(got.entity, arcs(&["A"]));
    assert_eq!(got.columns["sales.units"], Column::F64(vec![None]));
}

#[tokio::test]
async fn null_keys_refuse() {
    let g = grain_of(&grain_def(None)).unwrap();
    let d = day(&g, 2026, 1, 10);
    for key in [vec![None, Some("2026-01-10")], vec![Some("A"), None]] {
        let r = runner(vec![(
            "sales.units",
            grouped(vec![(key, Some(1.0))], false),
        )]);
        let err = reader(&r)
            .rows(&query(grain_def(None), &["sales.units"], d, d))
            .await
            .unwrap_err();
        assert!(matches!(err, PortError::Unavailable(_)), "{err:?}");
    }
}

const WORLD: &str = r#"
name: toy
module: ./toy.world.ts
stages:
  - name: daily
    grain: { entity: stores.store, time: sales.day, step: day }
targets:
  - { name: units, stage: daily, actual: sales.units, support: [0, .inf] }
producers:
  - { name: pusher, source: push, targets: [units] }
scoring:
  schedule: "0 5 * * *"
  observation_lag: 1d
  settle_after: 2d
  horizons: [1]
  coverage: [0.8]
"#;

#[tokio::test]
async fn host_module_runner_refuses() {
    let def = parse_world(WORLD).unwrap();
    let build = ModuleBuild {
        id: Arc::from("b-1"),
        schema_hash: [0; 16],
    };
    let c = ModuleCall {
        def: &def,
        build: &build,
        cx: WorldContext {
            stage: Arc::from("daily"),
            seed: 0,
            settled_through: 0,
        },
    };
    let refused = |e: PortError| {
        const WANT: &str =
            "module worlds run from plan 5: publish a build with `oxyc airdynamic publish`";
        assert!(matches!(&e, PortError::Refused(m) if m == WANT), "{e:?}");
    };
    let (m, rows) = (HostModuleRunner, StageRows::default());
    refused(m.derive(&c, rows.clone()).await.unwrap_err());
    refused(m.observe(&c, &rows, None).await.unwrap_err());
    refused(m.events(&c, &rows).await.unwrap_err());
    refused(m.ingest(&c, "pusher", &rows).await.unwrap_err());
}
