//! The `airdynamic_record` task end to end: a queued command from Oxygen's own producer,
//! routed into every world at the promoted revision and written by the one writer, over real
//! Postgres (the control plane) and `LiveAirhouseStore` on the in-process DuckDB. The harness
//! is the score task's (`score_run::fixtures`).

use crate::score_run::fixtures::{DAY_US, NOW, Stack, WORLD, exact_yaml};
use agentic_core::delegation::{NO_CLAIM, TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::task_executor::TaskExecutor;
use chrono::NaiveDate;
use oxy_airdynamic::ports::RecordPorts;
use oxy_airdynamic::ports::control::Clock;
use oxy_airdynamic_wire::command::{
    At, CommandGrain, CommandRow, Dist, MONITOR_PRODUCER, RecordCommand,
};
use oxy_airdynamic_wire::world::Step;
use oxy_api_airdynamic::record_task::{
    AIRDYNAMIC_RECORD_KIND, RecordExecutor, RecordReport, record_command, record_policy,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

const HALF_DAY_US: i64 = DAY_US / 2;

/// The toy world declaring `anomaly_monitor` as its push producer, named `name`.
fn monitor_yaml(name: &str) -> String {
    exact_yaml()
        .replace("name: toy", &format!("name: {name}"))
        .replace("pusher", MONITOR_PRODUCER)
}

/// Step `t`'s local start, as a command row names it.
fn period(t: i64) -> At {
    let day = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap() + chrono::Days::new(t as u64);
    At::PeriodStart {
        local: day
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .format("%Y-%m-%dT%H:%M:%S")
            .to_string(),
    }
}

fn row(entity: &str, t: i64, mean: f64, issued_at_us: Option<i64>) -> CommandRow {
    CommandRow {
        series: "units".into(),
        dims: BTreeMap::from([("stores.store".to_string(), entity.to_string())]),
        at: period(t),
        dist: Dist::NormalBand {
            mean,
            lo: mean - 5.0,
            hi: mean + 5.0,
            level: 0.95,
        },
        issued_at_us,
    }
}

/// Three forward rows (periods after the clock, t = 107..=109) and two hold-out rows (periods
/// before it, t = 101 and 102, each issued half a day into the day before).
fn monitor_rows() -> Vec<CommandRow> {
    let holdout = |t: i64| row("A", t, 10.0, Some((t - 1) * DAY_US + HALF_DAY_US));
    vec![
        row("A", 107, 10.0, None),
        row("A", 108, 11.0, None),
        row("A", 109, 12.0, None),
        holdout(101),
        holdout(102),
    ]
}

fn command(s: &Stack, rows: Vec<CommandRow>) -> RecordCommand {
    RecordCommand {
        workspace_id: s.ws,
        producer: MONITOR_PRODUCER.into(),
        model_version: "m1".into(),
        config_hash: "c1".into(),
        issued_at_us: NOW,
        grain: CommandGrain {
            step: Step::Day,
            timezone: Some("Asia/Tokyo".into()),
        },
        rows,
    }
}

async fn record(s: &Stack, cmd: &RecordCommand) -> RecordReport {
    record_command(&s.record_ports(), &s.definitions(), cmd, NOW)
        .await
        .expect("the command records")
}

/// One `airdynamic_record` task through `RecordExecutor`, to its outcome.
async fn run_task(s: &Stack, cmd: &RecordCommand) -> TaskOutcome {
    let id = Uuid::new_v4().to_string();
    let assignment = TaskAssignment {
        task_id: id.clone(),
        parent_task_id: None,
        run_id: id,
        spec: TaskSpec::Custom {
            kind: AIRDYNAMIC_RECORD_KIND.into(),
            payload: serde_json::to_value(cmd).unwrap(),
        },
        policy: Some(record_policy()),
        claim_epoch: NO_CLAIM,
    };
    let executor = RecordExecutor::new(s.record_ports(), Arc::new(s.definitions()));
    let mut task = executor.execute(assignment).await.expect("the task starts");
    task.outcomes.recv().await.expect("a terminal outcome")
}

fn count(s: &Stack, sql: &str) -> String {
    let rows = s.duck(sql);
    assert_eq!(rows.len(), 1, "{rows:?}");
    rows[0][0].clone().expect("a value")
}

#[tokio::test]
async fn a_monitor_command_records_and_scores() {
    let s = Stack::new().await;
    s.compile_world(WORLD, &monitor_yaml(WORLD)).await;
    let report = record(&s, &command(&s, monitor_rows())).await;
    assert_eq!((report.worlds, report.accepted, report.rejected), (1, 5, 0));
    assert!(report.skipped.is_empty(), "{report:?}");

    s.observe_rows(vec![("A", 101, Some(15.0)), ("A", 102, Some(12.0))]);
    let outcome = s.run_task().await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");

    let scores = s
        .read(&format!(
            "/scores?producer={MONITOR_PRODUCER}&backfill=true"
        ))
        .await;
    let rows = scores.as_array().expect("an array");
    assert_eq!(rows.len(), 1, "{scores}");
    assert_eq!(rows[0]["n"], 2, "the two hold-out rows: {scores}");
    assert_eq!(rows[0]["producer"], MONITOR_PRODUCER, "{scores}");

    let forward = count(
        &s,
        "SELECT CAST(count(*) AS VARCHAR) FROM oxy_airdynamic.predictions WHERE backfill = false",
    );
    assert_eq!(forward, "3", "the forward rows read back as not backfill");
}

#[tokio::test]
async fn a_clipped_band_is_accepted() {
    let s = Stack::new().await;
    s.compile_world(WORLD, &monitor_yaml(WORLD)).await;
    // Support is [0, inf): the low tail of this band clips to the support's floor.
    let mut clipped = row("A", 107, 1.0, None);
    clipped.dist = Dist::NormalBand {
        mean: 1.0,
        lo: -5.0,
        hi: 7.0,
        level: 0.95,
    };
    let report = record(&s, &command(&s, vec![clipped])).await;
    assert_eq!(report.rejected, 0, "{report:?}");
    assert_eq!(report.accepted, 1, "{report:?}");
}

#[tokio::test]
async fn a_repeated_command_writes_nothing_new() {
    let s = Stack::new().await;
    s.compile_world(WORLD, &monitor_yaml(WORLD)).await;
    let cmd = command(&s, monitor_rows());
    record(&s, &cmd).await;
    record(&s, &cmd).await;
    let rows = "SELECT CAST(count(*) AS VARCHAR) FROM oxy_airdynamic.predictions";
    let ids =
        "SELECT CAST(count(DISTINCT prediction_id) AS VARCHAR) FROM oxy_airdynamic.predictions";
    assert_eq!(count(&s, rows), "5", "one version per id");
    assert_eq!(count(&s, ids), "5");

    let mut changed = cmd.clone();
    changed.rows[0] = row("A", 107, 99.0, None);
    record(&s, &changed).await;
    assert_eq!(count(&s, rows), "6", "exactly one new version");
    assert_eq!(count(&s, ids), "5", "of an id already there");
}

#[tokio::test]
async fn no_declaring_world_succeeds_with_nothing_recorded() {
    let s = Stack::new().await;
    let other = monitor_yaml(WORLD).replace(MONITOR_PRODUCER, "someone_else");
    s.compile_world(WORLD, &other).await;
    let cmd = command(&s, monitor_rows());

    let report = record(&s, &cmd).await;
    assert_eq!((report.worlds, report.accepted, report.rejected), (0, 0, 0));
    assert_eq!(report.skipped, BTreeMap::from([("no_producer", 5)]));

    match run_task(&s, &cmd).await {
        TaskOutcome::Done { metadata, .. } => assert_eq!(
            metadata.expect("the report"),
            serde_json::json!({
                "worlds": 0, "accepted": 0, "rejected": 0, "skipped": { "no_producer": 5 },
            })
        ),
        other => panic!("expected success, got {other:?}"),
    }
}

#[tokio::test]
async fn no_world_at_the_promoted_revision_succeeds_with_nothing_recorded() {
    let s = Stack::new().await;
    let report = record(&s, &command(&s, monitor_rows())).await;
    assert_eq!((report.worlds, report.accepted), (0, 0));
    assert_eq!(report.skipped, BTreeMap::from([("no_world", 5)]));
}

#[tokio::test]
async fn two_worlds_both_record() {
    let s = Stack::new().await;
    s.compile_world(WORLD, &monitor_yaml(WORLD)).await;
    s.compile_world("toy2", &monitor_yaml("toy2")).await;
    let report = record(&s, &command(&s, monitor_rows())).await;
    assert_eq!(
        (report.worlds, report.accepted, report.rejected),
        (2, 10, 0)
    );
    let per_world = s.duck(
        "SELECT world, CAST(count(*) AS VARCHAR) FROM oxy_airdynamic.predictions \
         GROUP BY world ORDER BY world",
    );
    assert_eq!(
        per_world,
        [
            vec![Some("toy".into()), Some("5".into())],
            vec![Some("toy2".into()), Some("5".into())],
        ]
    );
}

#[tokio::test]
async fn source_is_oxygen() {
    let s = Stack::new().await;
    s.compile_world(WORLD, &monitor_yaml(WORLD)).await;
    record(&s, &command(&s, monitor_rows())).await;
    let sources = s.duck("SELECT DISTINCT source FROM oxy_airdynamic.predictions");
    assert_eq!(sources, [vec![Some("oxygen".into())]]);
}

#[tokio::test]
async fn a_stale_world_does_not_block_the_others() {
    let s = Stack::new().await;
    s.compile_world(WORLD, &monitor_yaml(WORLD)).await;
    s.compile_world("toy2", &monitor_yaml("toy2")).await;
    // toy2's stored hash drifts from what this binary computes: not compiled for it.
    s.corrupt_hash("toy2").await;
    let cmd = command(&s, monitor_rows());

    let err = record_command(&s.record_ports(), &s.definitions(), &cmd, NOW)
        .await
        .expect_err("the stale world fails the call");
    assert!(err.retryable(), "{err}");
    assert!(err.to_string().contains("toy2"), "{err}");
    let rows =
        "SELECT CAST(count(*) AS VARCHAR) FROM oxy_airdynamic.predictions WHERE world = 'toy'";
    assert_eq!(count(&s, rows), "5", "the good world holds its rows");

    let again = record_command(&s.record_ports(), &s.definitions(), &cmd, NOW).await;
    assert!(again.expect_err("still stale").retryable());
    assert_eq!(count(&s, rows), "5", "the retry wrote no new version");
}

/// One world taking both of Oxygen's producers: the monitor's measure through `from`, the
/// decision's output by name.
fn both_producers_yaml() -> String {
    exact_yaml().replace(
        "  - { name: pusher, source: push, targets: [units] }",
        &format!(
            "  - {{ name: {MONITOR_PRODUCER}, source: push, targets: [units], \
             from: {{ units: sales.units }} }}\n  \
             - {{ name: decision_reorder, source: push, targets: [units] }}"
        ),
    )
}

/// Step `t`'s start in Tokyo (UTC+9), as a scan's buckets carry it.
fn tokyo_start(t: i64) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::from_timestamp_micros(t * DAY_US - 9 * 3_600 * 1_000_000).unwrap()
}

fn point(t: i64, mean: f64) -> oxy_metric_monitoring::ScoredPoint {
    oxy_metric_monitoring::ScoredPoint {
        period_start: tokyo_start(t),
        expected: mean,
        lower: mean - 5.0,
        upper: mean + 5.0,
    }
}

/// A recording monitor on `sales.units` grouped by store, in Tokyo, scanned for stores A and
/// B: hold-out points at t = 101..=103 (the cutoff at 101's start), forward points at
/// t = 107..=109.
fn monitor_outcomes() -> Vec<oxy_metric_monitoring::MonitorOutcome> {
    use oxy_metric_monitoring::{
        Coverage, Direction, Granularity, MonitorEntry, MonitorOutcome, Sensitivity,
    };
    let monitor = MonitorEntry {
        measure: "sales.units".into(),
        time_dimension: "sales.day".into(),
        granularity: Granularity::Day,
        lookback_days: 90,
        seasonality: Some(vec![7]),
        sensitivity: Sensitivity::Medium,
        label: None,
        filters: vec![],
        group_by: Some("stores.store".into()),
        direction: Direction::Both,
        timezone: Some("Asia/Tokyo".into()),
        freshness: Some(std::time::Duration::from_secs(86_400)),
        week_start: None,
        record_forecasts: Some(true),
        grouped_by: None,
    };
    ["A", "B"]
        .into_iter()
        .map(|store| MonitorOutcome {
            entry: monitor.segment_for("stores.store", store.into()),
            anomalies: vec![],
            coverage: Coverage {
                measured: 90,
                required: 28,
            },
            holdout: (101..=103).map(|t| point(t, 10.0)).collect(),
            ahead: (107..=109).map(|t| point(t, 10.0)).collect(),
            test_start: Some(tokyo_start(101)),
        })
        .collect()
}

const REORDER: &str = r#"
record_forecasts: true
name: reorder
module: reorder.decision.ts
entities: { topic: stores, key: store }
horizon: { step: day, length: 3 }
scenarios: 4
seed: 7
inputs: { demand: { source: custom } }
state: { x: number }
policies: [{ export: reorderPolicy }]
parameters:
  ship_qty: { type: int, min: 0, max: 8, default: 0 }
outputs: [units]
metrics:
  lost: { sum: "units" }
goal:
  minimize: "p50(lost)"
"#;

fn detail(candidate: usize, entity: &str, t: usize, field: &str) -> oxy_decision::DetailRow {
    oxy_decision::DetailRow {
        candidate,
        entity: entity.into(),
        t,
        field: field.into(),
        quantiles: BTreeMap::from([
            ("p5".to_string(), Some(6.0)),
            ("p50".to_string(), Some(10.0)),
            ("p95".to_string(), Some(14.0)),
        ]),
    }
}

/// The view that owns the `stores` topic's key: the world's `grain.entity` is `stores.store`.
const STORES_VIEW: &str = "stores";

/// An evaluate run of `reorder` whose inputs were read at day 100, 09:00 in Tokyo: the
/// baseline's `outputs.units` for A and B at k = 0..=3 land on t = 100..=103 (k = 0 on the
/// step holding `issued_at`). A challenger's row and a state row ride along and are left out.
///
/// The spec's `key` is the bare `store`, as a decision file writes it; the rows name it
/// qualified against the topic's view by the same `qualify` (the decision core's) the run's
/// lister applies, so they route into a world whose `grain.entity` is `stores.store`.
fn decision_commands(ws: Uuid) -> Vec<RecordCommand> {
    use oxy_decision::airdynamic_record::{RunFacts, commands};
    use oxy_decision::entities::qualify;
    let spec = oxy_decision::parse(REORDER).expect("the decision parses");
    let member = qualify(STORES_VIEW, &spec.entities.key);
    assert_eq!(member, "stores.store");
    let run = RunFacts {
        workspace_id: ws,
        decision_name: "reorder".into(),
        issued_at_us: 100 * DAY_US,
        spec_hash: "spec-1".into(),
        module_hash: "a".repeat(64),
        current_parameters_hash: "b".repeat(64),
    };
    let mut rows: Vec<_> = ["A", "B"]
        .into_iter()
        .flat_map(|e| (0..=3).map(move |t| detail(0, e, t, "outputs.units")))
        .collect();
    rows.push(detail(1, "A", 1, "outputs.units"));
    rows.push(detail(0, "A", 1, "state.x"));
    commands(&run, &spec, &member, &rows)
}

/// A writer clock stopped at one instant (UTC microseconds).
struct StoppedAt(i64);

impl Clock for StoppedAt {
    fn now_us(&self) -> i64 {
        self.0
    }
}

/// Call 64: k = 0 is the step holding `issued_at`, already started when the run's inputs were
/// read, so a decision recorded promptly (an hour after `issued_at`, inside the one-step
/// grace) lands its k = 0 rows as backfill and every later step live.
#[tokio::test]
async fn a_prompt_decision_record_backfills_only_step_zero() {
    let s = Stack::new().await;
    s.compile_world(WORLD, &both_producers_yaml()).await;
    let decision = decision_commands(s.ws);
    let recorded_at = 100 * DAY_US + 3_600_000_000;
    let ports = RecordPorts {
        clock: Arc::new(StoppedAt(recorded_at)),
        ..s.record_ports()
    };
    let d = record_command(&ports, &s.definitions(), &decision[0], recorded_at)
        .await
        .expect("the command records");
    assert_eq!((d.worlds, d.accepted, d.rejected), (1, 8, 0), "{d:?}");
    let by_step = s.duck(
        "SELECT CAST(t AS VARCHAR), CAST(backfill AS VARCHAR), CAST(count(*) AS VARCHAR) \
         FROM oxy_airdynamic.predictions WHERE producer = 'decision_reorder' \
         GROUP BY t, backfill ORDER BY t",
    );
    let got: Vec<Vec<&str>> = (by_step.iter())
        .map(|r| r.iter().map(|c| c.as_deref().unwrap_or("NULL")).collect())
        .collect();
    assert_eq!(
        got,
        vec![
            vec!["100", "true", "2"],
            vec!["101", "false", "2"],
            vec!["102", "false", "2"],
            vec!["103", "false", "2"],
        ]
    );
}

/// `n` summed over `/scores` rows of `producer` (one row per horizon).
fn scored(scores: &serde_json::Value, producer: &str) -> u64 {
    (scores.as_array().expect("an array").iter())
        .filter(|r| r["producer"] == producer)
        .map(|r| r["n"].as_u64().expect("a count"))
        .sum()
}

/// Plan 4's exit, both producers in one world: commands built by the monitor's and the
/// decision's own `commands`, recorded by the executor, then scored over settled actuals.
#[tokio::test]
async fn monitor_and_decision_commands_score_in_one_world() {
    let s = Stack::new().await;
    s.compile_world(WORLD, &both_producers_yaml()).await;
    let now = chrono::DateTime::from_timestamp_micros(NOW).unwrap();

    let monitor =
        oxy_metric_monitoring::airdynamic_record::commands(s.ws, &monitor_outcomes(), now);
    assert_eq!(monitor.len(), 1, "one command per monitor, not per store");
    let decision = decision_commands(s.ws);
    assert_eq!(decision.len(), 1);
    assert_eq!(decision[0].producer, "decision_reorder");
    assert_eq!(decision[0].grain.timezone, None, "offsets carry no zone");

    let m = record(&s, &monitor[0]).await;
    assert_eq!((m.worlds, m.accepted, m.rejected), (1, 12, 0), "{m:?}");
    assert!(m.skipped.is_empty(), "{m:?}");
    let d = record(&s, &decision[0]).await;
    assert_eq!((d.worlds, d.accepted, d.rejected), (1, 8, 0), "{d:?}");
    assert!(d.skipped.is_empty(), "{d:?}");

    s.observe_rows(
        ["A", "B"]
            .into_iter()
            .flat_map(|e| (101..=103).map(move |t| (e, t, Some(11.0))))
            .collect(),
    );
    let outcome = s.run_task().await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");

    let scores = s.read("/scores?backfill=true").await;
    assert_eq!(
        scored(&scores, MONITOR_PRODUCER),
        6,
        "every hold-out row: {scores}"
    );
    assert_eq!(
        scored(&scores, "decision_reorder"),
        6,
        "every baseline row: {scores}"
    );

    let forward = count(
        &s,
        "SELECT CAST(count(*) AS VARCHAR) FROM oxy_airdynamic.predictions \
         WHERE backfill = false AND producer = 'anomaly_monitor'",
    );
    assert_eq!(forward, "6", "the forward rows stay live");
}

/// Call 66, the horizon mapping: a monitor backfilled at an origin on day 102 at noon in Tokyo
/// (freshness 1d, so its last trusted bucket is day 100) forecasts from day 101, the spike's
/// h = 1, and is issued at day 101's start. Built by the monitor's own one-origin builder and
/// recorded long after, that row scores at Airdynamic horizon 0 and is `backfill = true`.
#[tokio::test]
async fn a_backfilled_monitor_row_at_spike_h1_scores_at_horizon_zero() {
    let s = Stack::new().await;
    s.compile_world(WORLD, &both_producers_yaml()).await;
    let origin = chrono::DateTime::from_timestamp_micros(102 * DAY_US + 3 * 3_600_000_000)
        .expect("noon on day 102 in Tokyo");
    let mut store_a = monitor_outcomes().remove(0);
    store_a.holdout.clear();
    store_a.test_start = None;
    store_a.ahead = (101..=103).map(|t| point(t, 10.0)).collect();

    let cmds =
        oxy_metric_monitoring::airdynamic_record::backfill_commands(s.ws, &[store_a], origin);
    assert_eq!(cmds.len(), 1, "{cmds:?}");
    assert_eq!(
        cmds[0].issued_at_us,
        tokyo_start(101).timestamp_micros(),
        "issued at the step after the origin's last trusted bucket"
    );
    let m = record(&s, &cmds[0]).await;
    assert_eq!((m.worlds, m.accepted, m.rejected), (1, 3, 0), "{m:?}");

    let first = s.duck(
        "SELECT CAST(t AS VARCHAR), CAST(horizon AS VARCHAR), CAST(backfill AS VARCHAR) \
         FROM oxy_airdynamic.predictions WHERE producer = 'anomaly_monitor' ORDER BY t",
    );
    let got: Vec<Vec<&str>> = (first.iter())
        .map(|r| r.iter().map(|c| c.as_deref().unwrap_or("NULL")).collect())
        .collect();
    assert_eq!(
        got,
        vec![
            vec!["101", "0", "true"],
            vec!["102", "1", "true"],
            vec!["103", "2", "true"],
        ],
        "spike h = k lands at Airdynamic horizon k - 1, as backfill"
    );

    s.observe_rows((101..=103).map(|t| ("A", t, Some(11.0))).collect());
    let outcome = s.run_task().await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    let scores = s
        .read(&format!(
            "/scores?producer={MONITOR_PRODUCER}&backfill=true"
        ))
        .await;
    let at_zero: u64 = (scores.as_array().expect("an array").iter())
        .filter(|r| r["horizon"] == 0)
        .map(|r| r["n"].as_u64().expect("a count"))
        .sum();
    assert_eq!(at_zero, 1, "the h = 1 row scores at horizon 0: {scores}");
}
