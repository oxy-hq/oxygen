//! The committed `store_sales` pilot template (`pilot/store_sales/`): its bundled `world.js`
//! runs through the same runner production uses, over one crafted row per observation rule.
//! A vitest in `sdk/cli` fails when `world.js` is not the build of `store_sales.world.ts`.

use std::sync::Arc;

use oxy_airdynamic::ports::module::WorldModuleRunner;
use oxy_airdynamic::ports::semantic::{Column, StageRows};
use oxy_airdynamic_wire::codes::CensorKind;
use oxy_airdynamic_wire::world::{WorldDef, parse_world};

use super::module::{LIMITS, call, params, seeded, store_dir, v8};

const TEMPLATE: &str = include_str!("../../pilot/store_sales/store_sales.dynamic.yml");
const BUNDLE: &str = include_str!("../../pilot/store_sales/world.js");

/// Each placeholder of the template and the fixture member a runbook would put there.
const FILLED: [(&str, &str); 6] = [
    ("<store_dimension>", "stores.id"),
    ("<business_date>", "sales.date"),
    ("<timezone>", "America/New_York"),
    ("<chain_dimension>", "stores.region"),
    ("<hours_traded_measure>", "labor.hours_traded"),
    ("<net_sales_measure>", "sales.net_sales"),
];

fn filled(text: &str) -> String {
    FILLED
        .iter()
        .fold(text.to_string(), |t, (token, name)| t.replace(token, name))
}

fn world() -> WorldDef {
    parse_world(&filled(TEMPLATE)).expect("the filled template is a valid world")
}

const SETTLED_THROUGH: i64 = 20_000;
/// 2024-01-01 and 2024-01-02, as days since the epoch.
const NEW_YEAR: i64 = 19_723;

/// One row per rule: (entity, step, net sales, hours traded; `None` is no aux row).
#[allow(clippy::type_complexity)]
const CASES: [(&str, i64, Option<f64>, Option<f64>); 8] = [
    ("A", 19_700, None, Some(8.0)),         // null actual: missing
    ("A", 20_001, Some(50.0), Some(8.0)),   // past settledThrough: unsettled
    ("A", NEW_YEAR, Some(70.0), Some(8.0)), // a closed date: closed
    ("A", 19_730, Some(0.0), Some(0.0)),    // zero hours traded: closed
    ("A", 19_731, Some(30.0), Some(2.0)),   // under min_hours: right-censored
    ("A", 19_732, Some(90.0), Some(8.0)),   // a normal day: exact
    ("A", NEW_YEAR + 1, None, Some(8.0)),   // a null actual on a closed date: missing wins
    ("B", NEW_YEAR, Some(60.0), None),      // no aux row: closed_dates alone applies
];

fn stage_rows(value: impl Fn(usize) -> Option<f64>, member: &str, keep: &[usize]) -> StageRows {
    StageRows {
        entity: keep.iter().map(|&i| Arc::from(CASES[i].0)).collect(),
        t: keep.iter().map(|&i| CASES[i].1).collect(),
        columns: [(
            member.to_string(),
            Column::F64(keep.iter().map(|&i| value(i)).collect()),
        )]
        .into(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn store_sales_module_marks_each_kind() {
    let _dir = store_dir();
    let (def, build) = (world(), seeded(&filled(BUNDLE)).await);
    let all: Vec<usize> = (0..CASES.len()).collect();
    let with_hours: Vec<usize> = all
        .iter()
        .copied()
        .filter(|&i| CASES[i].3.is_some())
        .collect();
    let rows = stage_rows(|i| CASES[i].2, "sales.net_sales", &all);
    let aux = stage_rows(|i| CASES[i].3, "labor.hours_traded", &with_hours);
    let cx =
        params(serde_json::json!({ "closed_dates": "2024-01-01, 2024-01-02", "min_hours": 4 }));
    let mut c = call(&def, &build, cx);
    c.cx.settled_through = SETTLED_THROUGH;
    let got = v8(LIMITS).observe(&c, &rows, Some(&aux)).await.unwrap();

    let inf = f64::INFINITY;
    assert_eq!(got.t, CASES.map(|c| c.1).to_vec());
    assert_eq!(
        got.kind,
        vec![
            CensorKind::Missing,
            CensorKind::Unsettled,
            CensorKind::Closed,
            CensorKind::Closed,
            CensorKind::Right,
            CensorKind::Exact,
            CensorKind::Missing,
            CensorKind::Closed,
        ]
    );
    assert_eq!(got.lo, vec![-inf, 50.0, 70.0, 0.0, 30.0, 90.0, -inf, 60.0]);
    assert_eq!(got.hi, vec![inf, 50.0, 70.0, 0.0, inf, 90.0, inf, 60.0]);
}

/// Step `t`'s start in New York (UTC-5 for the days used here, before 1970's DST), as a scan's
/// buckets carry it.
fn new_york_start(t: i64) -> chrono::DateTime<chrono::Utc> {
    use crate::score_run::fixtures::DAY_US;
    chrono::DateTime::from_timestamp_micros(t * DAY_US + 5 * 3_600 * 1_000_000).unwrap()
}

/// The pilot's monitor as the runbook asks for it: one monitor on the world's actual, grouped
/// by the world's entity with no fixed filter, daily, in the world's timezone spelled the same,
/// backfilled at one origin for two stores.
fn pilot_backfill(ws: uuid::Uuid) -> Vec<oxy_airdynamic_wire::command::RecordCommand> {
    use crate::score_run::fixtures::DAY_US;
    use oxy_metric_monitoring::{
        Coverage, Direction, Granularity, MonitorEntry, MonitorOutcome, ScoredPoint, Sensitivity,
    };
    let monitor = MonitorEntry {
        measure: "sales.net_sales".into(),
        time_dimension: "sales.date".into(),
        granularity: Granularity::Day,
        lookback_days: 90,
        seasonality: Some(vec![7]),
        sensitivity: Sensitivity::Medium,
        label: None,
        filters: vec![],
        group_by: Some("stores.id".into()),
        direction: Direction::Both,
        timezone: Some("America/New_York".into()),
        freshness: Some(std::time::Duration::from_secs(86_400)),
        week_start: None,
        record_forecasts: Some(true),
        grouped_by: None,
    };
    let point = |t: i64| ScoredPoint {
        period_start: new_york_start(t),
        expected: 100.0,
        lower: 90.0,
        upper: 110.0,
    };
    let outcomes: Vec<MonitorOutcome> = ["A", "B"]
        .into_iter()
        .map(|store| MonitorOutcome {
            entry: monitor.segment_for("stores.id", store.into()),
            anomalies: vec![],
            coverage: Coverage {
                measured: 90,
                required: 28,
            },
            holdout: vec![],
            ahead: (101..=103).map(point).collect(),
            test_start: None,
        })
        .collect();
    // Noon on day 102 in New York.
    let origin = chrono::DateTime::from_timestamp_micros(102 * DAY_US + 17 * 3_600_000_000)
        .expect("a valid instant");
    oxy_metric_monitoring::airdynamic_record::backfill_commands(ws, &outcomes, origin)
}

/// The filled template takes the monitor's rows: its producer maps `net_sales` from the
/// monitor's measure, so a backfill records every row rather than skipping them `no_target`.
#[tokio::test]
async fn the_filled_template_records_a_pilot_monitor_backfill() {
    use crate::score_run::fixtures::{NOW, Stack};
    use oxy_api_airdynamic::record_task::record_command;

    let s = Stack::new().await;
    s.compile_world("store_sales", &filled(TEMPLATE)).await;
    let cmds = pilot_backfill(s.ws);
    assert_eq!(cmds.len(), 1, "{cmds:?}");
    let rows = cmds[0].rows.len() as u32;
    assert_eq!(rows, 6, "two stores, three steps ahead");
    let report = record_command(&s.record_ports(), &s.definitions(), &cmds[0], NOW)
        .await
        .expect("the command records");
    assert_eq!(
        (report.worlds, report.accepted, report.rejected),
        (1, rows, 0),
        "{report:?}"
    );
    assert!(report.skipped.is_empty(), "{report:?}");
}
