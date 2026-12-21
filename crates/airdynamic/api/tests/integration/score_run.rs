//! The `airdynamic_score` task end to end: a whole run of a world over real Postgres (the
//! control plane) and `LiveAirhouseStore` on the in-process DuckDB, with a fake semantic
//! reader. Every other port is `production_ports`'. The executor's failure text decides the
//! queue's retry (`airdynamic:retryable`), so each refusal is checked by that text.

pub(crate) mod fixtures;

use agentic_core::delegation::TaskOutcome;
use fixtures::{Stack, WORLD, exact_yaml, local_day_start, module_yaml, prior_bits, scalar};
use oxy_airdynamic::ports::store::AirhouseStore;
use oxy_api_airdynamic::score_task::{AIRDYNAMIC_SCORE_KIND, RETRYABLE, ScorePayload};
use uuid::Uuid;

fn failed(outcome: TaskOutcome) -> String {
    match outcome {
        TaskOutcome::Failed(why) => why,
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[test]
fn the_kind_and_payload_are_the_stored_contract() {
    assert_eq!(AIRDYNAMIC_SCORE_KIND, "airdynamic_score");
    let p = ScorePayload {
        workspace_id: Uuid::from_u128(1),
        world: "toy".into(),
        force_from: Some(3),
    };
    assert_eq!(
        serde_json::to_value(&p).unwrap(),
        serde_json::json!({
            "workspace_id": "00000000-0000-0000-0000-000000000001",
            "world": "toy",
            "force_from": 3,
        })
    );
}

#[tokio::test]
async fn exact_world_scores_end_to_end() {
    let s = Stack::new().await;
    s.compile(&exact_yaml()).await;
    s.record_two().await;
    s.observe();
    let outcome = s.run_task().await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");

    let by_producer = s.duck(
        "SELECT producer, CAST(count(*) AS VARCHAR) FROM oxy_airdynamic.scores \
         GROUP BY producer ORDER BY producer",
    );
    assert_eq!(
        by_producer,
        [
            vec![Some("pusher".into()), Some("2".into())],
            vec![Some("ref:zero".into()), Some("2".into())],
        ],
        "one score per prediction, one per reference"
    );
    let markers = s.duck(
        "SELECT CAST(watermark AS VARCHAR) FROM oxy_airdynamic.run_commits WHERE kind = 'score'",
    );
    assert_eq!(markers, [vec![Some("105".into())]], "one score run marker");
    assert_eq!(
        s.live_watermark().await,
        Some(105),
        "the watermark advanced"
    );
    assert!(
        s.score_check_summaries().await > 0,
        "the run's check summary is recorded"
    );
}

/// A real run's rows, read back through the read routes: the pusher's two settled
/// predictions aggregate to one scores row and one coverage cell.
#[tokio::test]
async fn a_scored_run_reads_back_through_the_routes() {
    let s = Stack::new().await;
    s.compile(&exact_yaml()).await;
    s.record_two().await;
    s.observe();
    assert!(matches!(s.run_task().await, TaskOutcome::Done { .. }));

    let scores = s.read("/scores?producer=pusher").await;
    let rows = scores.as_array().expect("an array");
    assert_eq!(rows.len(), 1, "{scores}");
    let row = &rows[0];
    assert_eq!(row["target"], "units", "{row}");
    assert_eq!(row["horizon"], 1, "{row}");
    assert_eq!(row["n"], 2, "{row}");
    assert_eq!(row["n_informative"], 2, "{row}");
    assert!(row["vwe"].as_f64().is_some(), "{row}");

    let coverage = s.read("/coverage?producer=pusher").await;
    let cells = coverage.as_array().expect("an array");
    assert_eq!(cells.len(), 1, "{coverage}");
    assert_eq!(cells[0]["level"], 0.8, "{coverage}");
    assert_eq!(cells[0]["n"], 2, "{coverage}");
}

/// PR 3a's carry C1: every row with a `t` gets its local period start in `target_time`, in
/// the stage's own zone (`Asia/Tokyo` here, so a UTC reading would show 15:00 the day before).
#[tokio::test]
async fn target_time_is_the_local_period_start() {
    let s = Stack::new().await;
    s.compile(&exact_yaml()).await;
    s.record_two().await;
    s.observe();
    assert!(matches!(s.run_task().await, TaskOutcome::Done { .. }));
    let want = Some(local_day_start(101));
    for table in ["predictions", "observations", "scores"] {
        let got = s.duck(&format!(
            "SELECT DISTINCT CAST(target_time AS VARCHAR) FROM oxy_airdynamic.{table} \
             WHERE t = 101"
        ));
        assert_eq!(got, [vec![want.clone()]], "{table}");
    }
    let missing = s.duck(
        "SELECT CAST(t AS VARCHAR), CAST(target_time AS VARCHAR) FROM oxy_airdynamic.checks \
         WHERE t IS NOT NULL ORDER BY t",
    );
    assert!(!missing.is_empty(), "the null observation's check has a t");
    for row in missing {
        let t: i64 = row[0].as_deref().unwrap().parse().unwrap();
        assert_eq!(row[1], Some(local_day_start(t)), "checks at t = {t}");
    }
}

#[tokio::test]
async fn rerun_is_bit_identical() {
    let s = Stack::new().await;
    s.compile(&exact_yaml()).await;
    s.record_two().await;
    s.observe();
    assert!(matches!(s.run_task().await, TaskOutcome::Done { .. }));
    let scope = s.scope();
    let before = prior_bits(&s.store().committed(&scope).await.unwrap());
    let scores = scalar(&s.duck("SELECT CAST(count(*) AS VARCHAR) FROM oxy_airdynamic.scores"));

    assert!(matches!(s.run_task().await, TaskOutcome::Done { .. }));
    let after = prior_bits(&s.store().committed(&scope).await.unwrap());
    let again = scalar(&s.duck("SELECT CAST(count(*) AS VARCHAR) FROM oxy_airdynamic.scores"));
    assert_eq!(scores, again, "the rerun wrote no new score");
    assert_eq!(before, after, "the committed reads are bit-identical");
    let markers = s.duck("SELECT run_id FROM oxy_airdynamic.run_commits WHERE kind = 'score'");
    assert_eq!(markers.len(), 2, "both runs committed");
}

/// Review focus 3: a module world before plan 5 has no production build. The run fails with
/// `NoBuild` naming `oxyc airdynamic publish`, is not retried, appends nothing and moves no
/// watermark.
#[tokio::test]
async fn module_world_is_no_build_and_not_retried() {
    let s = Stack::new().await;
    s.compile(&module_yaml()).await;
    let why = failed(s.run_task().await);
    assert_eq!(
        why,
        format!(
            "world {WORLD} has no production build: publish one with `oxyc airdynamic publish`"
        )
    );
    assert!(!why.starts_with(RETRYABLE), "{why}");
    assert!(!s.policy_retries(&why), "the policy does not retry {why}");
    let tables = s.duck(
        "SELECT CAST(count(*) AS VARCHAR) FROM information_schema.tables \
         WHERE table_schema = 'oxy_airdynamic'",
    );
    assert_eq!(scalar(&tables), "0", "the store was never reached");
    assert_eq!(s.live_watermark().await, None, "the watermark did not move");
}

/// Review focus 4: a workspace with no Airhouse tenant fails the task without retrying.
#[tokio::test]
async fn no_airhouse_fails_without_retry() {
    let s = Stack::without_airhouse().await;
    s.compile(&exact_yaml()).await;
    s.observe();
    let why = failed(s.run_task().await);
    assert!(why.contains("no Airhouse"), "{why}");
    assert!(!why.starts_with(RETRYABLE), "{why}");
    assert!(!s.policy_retries(&why));
    assert_eq!(s.live_watermark().await, None);
}

#[tokio::test]
async fn not_compiled_is_retryable() {
    let s = Stack::new().await;
    let why = failed(s.run_task().await);
    assert!(why.starts_with(&format!("{RETRYABLE}: ")), "{why}");
    assert!(why.contains("is not compiled yet"), "{why}");
    assert!(s.policy_retries(&why));
}

/// PR 3a's carry C3: the failed run keeps its lease (no release call), so the retry's claim is
/// `Busy` until it expires, and `Busy` must reach the queue as retryable. S8's backoff (30 s
/// doubling to 600 s over 6 retries, about 1 530 s) outlasts the 900 s lease.
#[tokio::test]
async fn busy_is_a_retryable_failure() {
    let s = Stack::new().await;
    let first = failed(s.run_task().await);
    assert!(first.starts_with(RETRYABLE), "{first}");
    let busy = failed(s.run_task().await);
    assert!(
        busy.starts_with(&format!("{RETRYABLE}: another run holds the lease")),
        "{busy}"
    );
    assert!(s.policy_retries(&busy));
    let total_ms: u64 = (0..6).map(fixtures::backoff_ms).sum();
    assert!(
        total_ms > (oxy_api_airdynamic::LEASE_SECS as u64) * 1_000,
        "S8's retries outlast the lease: {total_ms}ms"
    );
}

#[tokio::test]
async fn enqueue_queues_a_root_task_and_no_ledger_run() {
    let s = Stack::new().await;
    let p = ScorePayload {
        workspace_id: s.ws,
        world: WORLD.into(),
        force_from: None,
    };
    let task_id = s.enqueue(&p).await;
    let (kind, policy) = s.queued_task(&task_id).await;
    assert_eq!(kind, AIRDYNAMIC_SCORE_KIND);
    assert_eq!(
        policy,
        serde_json::to_value(oxy_api_airdynamic::score_task::score_policy()).unwrap()
    );
    assert_eq!(s.root_source_type(&task_id).await, AIRDYNAMIC_SCORE_KIND);
    assert_eq!(s.ledger_runs().await, 0, "the run id is minted at claim");
    assert_eq!(s.enqueue(&p).await, task_id, "a repeat joins the live task");
    let rescore = ScorePayload {
        force_from: Some(90),
        ..p.clone()
    };
    assert_ne!(
        s.enqueue(&rescore).await,
        task_id,
        "a rescore queues its own"
    );
    assert_eq!(s.score_roots().await, 2, "the repeat's run row rolled back");
}
