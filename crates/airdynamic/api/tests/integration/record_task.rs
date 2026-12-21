//! The `airdynamic_record` task end to end: a queued command from Oxygen's own producer,
//! routed into every world at the promoted revision and written by the one writer, over real
//! Postgres (the control plane) and `LiveAirhouseStore` on the in-process DuckDB. The harness
//! is the score task's (`score_run::fixtures`).

use crate::score_run::fixtures::{DAY_US, NOW, Stack, WORLD, exact_yaml};
use agentic_core::delegation::{NO_CLAIM, TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::task_executor::TaskExecutor;
use chrono::NaiveDate;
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
