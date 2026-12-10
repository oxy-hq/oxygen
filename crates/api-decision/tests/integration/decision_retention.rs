//! Decision retention (DE-12) against a real database: what each prune deletes, and what it
//! keeps because something still reads it.

use std::collections::{BTreeMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use entity::{decision_run_candidates, decision_run_scenario_metrics, decision_runs};
use oxy_api_decision::decision::detail::{DetailFilter, DetailSink, DetailStatus};
use oxy_api_decision::decision::retention::{self, Limits};
use oxy_api_decision::decision::search_trace::{self, TraceError};
use oxy_api_decision::decision::store::{self, Claimant, NewCandidate, NewRun, Outcome};
use oxy_decision::DetailRow;
use oxy_decision::hooks::BatchTotals;
use oxy_surface_core::decision_ports::DecisionExperiments;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, PaginatorTrait,
    QueryFilter, Statement,
};
use serde_json::json;
use uuid::Uuid;

use crate::common::{Schema, fresh_db};

mod builds;

/// One run as a test wants it: everything a keep rule reads.
struct Seed<'a> {
    workspace: Uuid,
    decision: &'a str,
    mode: &'a str,
    status: &'a str,
    days_ago: i32,
    app: Option<&'a str>,
    listed: &'a [&'a str],
    environment: Option<&'a str>,
    detail_written: bool,
}

impl<'a> Seed<'a> {
    fn done(workspace: Uuid, days_ago: i32) -> Self {
        Seed {
            workspace,
            decision: "pricing",
            mode: "optimize",
            status: "done",
            days_ago,
            app: None,
            listed: &[],
            environment: None,
            detail_written: true,
        }
    }
}

async fn seed(db: &DatabaseConnection, s: Seed<'_>) -> Uuid {
    let run_id = Uuid::new_v4();
    store::queue_run(
        db,
        NewRun {
            run_id,
            workspace_id: s.workspace,
            revision_id: Uuid::new_v4(),
            decision_name: s.decision.into(),
            app_slug: s.app.map(str::to_string),
            environment: s.environment.map(str::to_string),
            mode: s.mode.into(),
            seed: -1,
            spec_hash: "s".into(),
            control_schema_revision: None,
            module_hash: "m".into(),
            initial_state_hash: "i".into(),
            current_parameters_hash: "c".into(),
            inputs_as_of: json!({}),
            parameter_space: json!({}),
            budgets: json!({}),
            request: json!({}),
        },
    )
    .await
    .unwrap();
    store::save_batch(db, Claimant::no_claim(run_id), &totals(4, 5))
        .await
        .unwrap();
    if s.status == "running" {
        store::mark_running(db, Claimant::no_claim(run_id))
            .await
            .unwrap();
        return run_id;
    }
    store::mark_running(db, Claimant::no_claim(run_id))
        .await
        .unwrap();
    let detail = match s.detail_written {
        true => DetailStatus::Written { rows: 12 },
        false => DetailStatus::Unavailable("no Airhouse".into()),
    };
    let out = Outcome {
        candidates: vec![candidate()],
        batches_done: 1,
        detail_status: Some(detail.as_column()),
        ..Default::default()
    };
    assert!(
        store::finish_run(db, Claimant::no_claim(run_id), out)
            .await
            .unwrap()
    );
    exec(
        db,
        "UPDATE decision_runs SET status = $2, \
             finished_at = now() - make_interval(days => $3), listed_apps = $4 \
         WHERE run_id = $1",
        vec![
            run_id.into(),
            s.status.into(),
            s.days_ago.into(),
            json!(s.listed).into(),
        ],
    )
    .await;
    run_id
}

fn totals(candidates: usize, scenarios: u32) -> BatchTotals {
    (0..candidates)
        .map(|c| {
            let per = (0..scenarios)
                .map(|s| (s, BTreeMap::from([("profit".to_string(), 1.0)])))
                .collect();
            (c, per)
        })
        .collect()
}

fn candidate() -> NewCandidate {
    NewCandidate {
        ordinal: 0,
        role: "baseline".into(),
        parameters: json!({"p": 1}),
        scenarios_scored: 5,
        score: json!({}),
        metrics: json!({}),
        vs_baseline: None,
    }
}

async fn exec(db: &DatabaseConnection, sql: &str, values: Vec<sea_orm::Value>) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .await
    .unwrap();
}

async fn metric_rows(db: &DatabaseConnection, run_id: Uuid) -> u64 {
    decision_run_scenario_metrics::Entity::find()
        .filter(decision_run_scenario_metrics::Column::RunId.eq(run_id))
        .count(db)
        .await
        .unwrap()
}

async fn run(db: &DatabaseConnection, run_id: Uuid) -> decision_runs::Model {
    store::get_run(db, run_id).await.unwrap().unwrap()
}

fn limits() -> Limits {
    Limits {
        runs: 50,
        rows: 7,
        budget: Duration::from_secs(30),
    }
}

// ---- scenario metrics --------------------------------------------------------------

#[tokio::test]
async fn an_old_finished_runs_metrics_go_and_its_run_and_candidates_stay() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let old = seed(&db, Seed::done(ws, 31)).await;
    let newest = seed(&db, Seed::done(ws, 1)).await;

    let pruned = retention::metrics::prune(&db, 30, limits()).await.unwrap();

    assert_eq!(pruned.runs, 1);
    assert_eq!(pruned.rows, 20, "4 candidates × 5 scenarios × 1 metric");
    assert_eq!(metric_rows(&db, old).await, 0);
    assert!(run(&db, old).await.metrics_pruned_at.is_some());
    let candidates = decision_run_candidates::Entity::find()
        .filter(decision_run_candidates::Column::RunId.eq(old))
        .count(&db)
        .await
        .unwrap();
    assert_eq!(candidates, 1, "candidates are kept");
    assert_eq!(metric_rows(&db, newest).await, 20);
}

#[tokio::test]
async fn a_run_inside_the_window_keeps_its_metrics() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let recent = seed(&db, Seed::done(ws, 29)).await;
    seed(&db, Seed::done(ws, 1)).await;

    retention::metrics::prune(&db, 30, limits()).await.unwrap();

    assert_eq!(metric_rows(&db, recent).await, 20);
    assert!(run(&db, recent).await.metrics_pruned_at.is_none());
}

/// Resume reads the stored batches of a run that has not finished, however old.
#[tokio::test]
async fn a_run_that_has_not_finished_keeps_its_metrics() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let running = seed(
        &db,
        Seed {
            status: "running",
            ..Seed::done(ws, 0)
        },
    )
    .await;
    exec(
        &db,
        "UPDATE decision_runs SET queued_at = now() - interval '400 days' WHERE run_id = $1",
        vec![running.into()],
    )
    .await;

    retention::metrics::prune(&db, 30, limits()).await.unwrap();

    assert_eq!(metric_rows(&db, running).await, 20);
}

/// The newest done run of a mode keeps its search trace, however old.
#[tokio::test]
async fn the_newest_done_run_of_each_mode_keeps_its_metrics() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let only = seed(&db, Seed::done(ws, 200)).await;
    let evaluate = seed(
        &db,
        Seed {
            mode: "evaluate",
            ..Seed::done(ws, 200)
        },
    )
    .await;
    let staging = seed(
        &db,
        Seed {
            environment: Some("staging"),
            ..Seed::done(ws, 200)
        },
    )
    .await;

    retention::metrics::prune(&db, 30, limits()).await.unwrap();

    assert_eq!(
        metric_rows(&db, only).await,
        20,
        "newest production optimize"
    );
    assert_eq!(metric_rows(&db, evaluate).await, 20);
    assert_eq!(metric_rows(&db, staging).await, 20);
}

/// `ctx.math.latestRun` answers each app the newest done run it may read: one it started,
/// or one its build listed. Each app's newest is kept, not only the decision's newest.
#[tokio::test]
async fn each_apps_newest_done_run_is_kept() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let started_by_a = seed(
        &db,
        Seed {
            app: Some("a"),
            ..Seed::done(ws, 100)
        },
    )
    .await;
    let listed_by_b = seed(
        &db,
        Seed {
            listed: &["b"],
            ..Seed::done(ws, 90)
        },
    )
    .await;
    let older_by_a = seed(
        &db,
        Seed {
            app: Some("a"),
            ..Seed::done(ws, 120)
        },
    )
    .await;
    seed(&db, Seed::done(ws, 1)).await;

    retention::metrics::prune(&db, 30, limits()).await.unwrap();

    assert_eq!(metric_rows(&db, started_by_a).await, 20);
    assert_eq!(metric_rows(&db, listed_by_b).await, 20);
    assert_eq!(metric_rows(&db, older_by_a).await, 0, "not a's newest");
}

/// Only a `done` run is what `latestRun` answers: an old failed or partial run goes even
/// when nothing newer exists.
#[tokio::test]
async fn an_old_run_that_did_not_finish_done_is_never_kept_as_the_newest() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let mut ids = vec![];
    for status in ["failed", "partial", "cancelled"] {
        ids.push(
            seed(
                &db,
                Seed {
                    status,
                    ..Seed::done(ws, 60)
                },
            )
            .await,
        );
    }

    retention::metrics::prune(&db, 30, limits()).await.unwrap();

    for id in ids {
        assert_eq!(metric_rows(&db, id).await, 0);
    }
}

/// Deletes go in chunks (here 7 rows) and a second pass finds nothing: a pass cut short
/// leaves the run unmarked, and the next one finishes it.
#[tokio::test]
async fn a_prune_is_chunked_and_idempotent() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let old = seed(&db, Seed::done(ws, 40)).await;
    seed(&db, Seed::done(ws, 1)).await;

    let cut = Limits {
        budget: Duration::ZERO,
        ..limits()
    };
    let first = retention::metrics::prune(&db, 30, cut).await.unwrap();
    assert!(first.more, "the budget ran out with rows left");
    assert!(metric_rows(&db, old).await < 20);
    assert!(run(&db, old).await.metrics_pruned_at.is_none());

    let rest = retention::metrics::prune(&db, 30, limits()).await.unwrap();
    assert_eq!(rest.runs, 1);
    assert_eq!(metric_rows(&db, old).await, 0);
    let again = retention::metrics::prune(&db, 30, limits()).await.unwrap();
    assert_eq!((again.runs, again.rows, again.more), (0, 0, false));
}

#[tokio::test]
async fn a_pruned_runs_search_trace_says_so() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let old = seed(&db, Seed::done(ws, 40)).await;
    seed(&db, Seed::done(ws, 1)).await;
    retention::metrics::prune(&db, 30, limits()).await.unwrap();

    let err = search_trace::trace(&db, &run(&db, old).await)
        .await
        .unwrap_err();

    assert!(matches!(err, TraceError::Pruned), "{err:?}");
}

// ---- Airhouse detail ---------------------------------------------------------------

/// Records each delete; fails them when `fail` is set.
#[derive(Default)]
struct Sink {
    deleted: Mutex<Vec<(Uuid, Vec<Uuid>)>>,
    fail: bool,
}

#[async_trait]
impl DetailSink for Sink {
    async fn write(&self, _: Uuid, _: Uuid, _: &[DetailRow]) -> Result<DetailStatus, String> {
        unreachable!("retention never writes detail")
    }

    async fn read(&self, _: Uuid, _: Uuid, _: DetailFilter) -> Result<Vec<DetailRow>, String> {
        unreachable!("retention never reads detail")
    }

    async fn delete(&self, workspace_id: Uuid, run_ids: &[Uuid]) -> Result<(), String> {
        if self.fail {
            return Err("airhouse is down".into());
        }
        let mut ids = run_ids.to_vec();
        ids.sort();
        self.deleted.lock().unwrap().push((workspace_id, ids));
        Ok(())
    }
}

impl Sink {
    fn deleted(&self) -> HashSet<Uuid> {
        let all = self.deleted.lock().unwrap();
        all.iter()
            .flat_map(|(_, ids)| ids.iter().copied())
            .collect()
    }
}

/// The runs an experiment froze a suggestion from, per workspace.
#[derive(Default)]
struct Frozen {
    runs: HashSet<Uuid>,
    fail: bool,
}

#[async_trait]
impl DecisionExperiments for Frozen {
    async fn frozen_runs(&self, _: &DatabaseConnection, _: Uuid) -> Result<HashSet<Uuid>, String> {
        match self.fail {
            true => Err("experiments unavailable".into()),
            false => Ok(self.runs.clone()),
        }
    }
}

#[tokio::test]
async fn an_old_runs_detail_is_deleted_and_the_run_says_so() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let old = seed(&db, Seed::done(ws, 91)).await;
    let recent = seed(&db, Seed::done(ws, 89)).await;
    seed(&db, Seed::done(ws, 1)).await;
    let sink = Sink::default();

    let pruned = retention::detail::prune(&db, &sink, &Frozen::default(), 90, limits())
        .await
        .unwrap();

    assert_eq!(pruned.runs, 1);
    assert_eq!(sink.deleted(), HashSet::from([old]));
    assert_eq!(sink.deleted.lock().unwrap()[0].0, ws);
    let row = run(&db, old).await;
    assert!(row.detail_pruned_at.is_some());
    assert_eq!(
        row.detail_status.as_deref(),
        Some("unavailable: pruned after 90 days")
    );
    assert!(run(&db, recent).await.detail_pruned_at.is_none());
}

/// An experiment's report links to the run it tested; its detail stays.
#[tokio::test]
async fn a_run_an_experiment_froze_keeps_its_detail() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let tested = seed(&db, Seed::done(ws, 200)).await;
    let other = seed(&db, Seed::done(ws, 200)).await;
    seed(&db, Seed::done(ws, 1)).await;
    let sink = Sink::default();
    let frozen = Frozen {
        runs: HashSet::from([tested]),
        fail: false,
    };

    retention::detail::prune(&db, &sink, &frozen, 90, limits())
        .await
        .unwrap();

    assert_eq!(sink.deleted(), HashSet::from([other]));
    assert!(run(&db, tested).await.detail_pruned_at.is_none());
}

/// The scheduled job that applies a decision reads the newest run's detail back.
#[tokio::test]
async fn the_newest_done_run_of_each_mode_keeps_its_detail() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let only = seed(&db, Seed::done(ws, 300)).await;
    let sink = Sink::default();

    retention::detail::prune(&db, &sink, &Frozen::default(), 90, limits())
        .await
        .unwrap();

    assert!(sink.deleted().is_empty());
    assert!(run(&db, only).await.detail_pruned_at.is_none());
}

/// A run whose detail was never written has nothing in Airhouse: it is marked without a
/// delete, and its own reason stays.
#[tokio::test]
async fn a_run_with_no_written_detail_is_marked_without_a_delete() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let unwritten = seed(
        &db,
        Seed {
            detail_written: false,
            ..Seed::done(ws, 100)
        },
    )
    .await;
    seed(&db, Seed::done(ws, 1)).await;
    let sink = Sink::default();

    retention::detail::prune(&db, &sink, &Frozen::default(), 90, limits())
        .await
        .unwrap();

    assert!(sink.deleted().is_empty());
    let row = run(&db, unwritten).await;
    assert!(row.detail_pruned_at.is_some());
    assert_eq!(
        row.detail_status.as_deref(),
        Some("unavailable: no Airhouse")
    );
}

/// Review F1: a write that failed partway (a chunk refused, the 120 s limit) may have left
/// rows in Airhouse, and so may a run that asked for detail and died before recording how the
/// write went; the delete covers both. Review F4: a run that never asked for detail has no
/// status and no rows, so it gets no delete and keeps its empty status.
#[tokio::test]
async fn a_run_whose_detail_write_failed_partway_has_its_rows_deleted() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let failed = seed(&db, Seed::done(ws, 100)).await;
    let unrecorded = seed(&db, Seed::done(ws, 100)).await;
    let never_asked = seed(&db, Seed::done(ws, 100)).await;
    seed(&db, Seed::done(ws, 1)).await;
    let set = "UPDATE decision_runs SET detail_status = $2, request = $3 WHERE run_id = $1";
    let timed_out = "failed: writing detail timed out after 120s";
    let none = Option::<String>::None;
    let asked = json!({ "detail": true });
    let not_asked = json!({ "detail": false });
    exec(
        &db,
        set,
        vec![failed.into(), timed_out.into(), asked.clone().into()],
    )
    .await;
    exec(
        &db,
        set,
        vec![unrecorded.into(), none.clone().into(), asked.into()],
    )
    .await;
    exec(
        &db,
        set,
        vec![never_asked.into(), none.into(), not_asked.into()],
    )
    .await;
    let sink = Sink::default();

    retention::detail::prune(&db, &sink, &Frozen::default(), 90, limits())
        .await
        .unwrap();

    assert_eq!(sink.deleted(), HashSet::from([failed, unrecorded]));
    for id in [failed, unrecorded] {
        let row = run(&db, id).await;
        assert!(row.detail_pruned_at.is_some());
        assert_eq!(
            row.detail_status.as_deref(),
            Some("unavailable: pruned after 90 days")
        );
    }
    let row = run(&db, never_asked).await;
    assert!(row.detail_pruned_at.is_some());
    assert_eq!(row.detail_status, None);
}

/// A failed Airhouse delete marks nothing, so the next pass tries again.
#[tokio::test]
async fn a_failed_delete_marks_nothing() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let old = seed(&db, Seed::done(ws, 100)).await;
    seed(&db, Seed::done(ws, 1)).await;
    let down = Sink {
        fail: true,
        ..Default::default()
    };

    retention::detail::prune(&db, &down, &Frozen::default(), 90, limits())
        .await
        .unwrap();
    assert!(run(&db, old).await.detail_pruned_at.is_none());

    let up = Sink::default();
    retention::detail::prune(&db, &up, &Frozen::default(), 90, limits())
        .await
        .unwrap();
    assert_eq!(up.deleted(), HashSet::from([old]));
    assert!(run(&db, old).await.detail_pruned_at.is_some());
}

/// Without the experiments' answer nothing in that workspace is known to be safe to drop.
#[tokio::test]
async fn no_answer_from_experiments_prunes_nothing_there() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let old = seed(&db, Seed::done(ws, 100)).await;
    seed(&db, Seed::done(ws, 1)).await;
    let sink = Sink::default();
    let frozen = Frozen {
        runs: HashSet::new(),
        fail: true,
    };

    retention::detail::prune(&db, &sink, &frozen, 90, limits())
        .await
        .unwrap();

    assert!(sink.deleted().is_empty());
    assert!(run(&db, old).await.detail_pruned_at.is_none());
}

// ---- The hourly fleet job ------------------------------------------------------------

/// Every limit off: nothing to do, so no loop is started.
#[tokio::test]
async fn the_fleet_job_starts_nothing_when_every_limit_is_off() {
    let (db, _) = fresh_db(Schema::Central).await;
    let off = oxy_surface_core::config::DecisionRetentionConfig {
        metrics_days: None,
        detail_days: None,
        builds_kept: Some(10),
    };

    let started = retention::spawn(
        db,
        tokio_util::sync::CancellationToken::new(),
        std::sync::Arc::new(Sink::default()),
        std::sync::Arc::new(Frozen::default()),
        off,
    );

    assert!(!started);
}

/// The job claims its interval and runs a whole pass: metrics, then detail.
#[tokio::test]
async fn the_fleet_job_runs_a_pass_once_it_claims_the_interval() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let old = seed(&db, Seed::done(ws, 120)).await;
    seed(&db, Seed::done(ws, 1)).await;
    let sink = std::sync::Arc::new(Sink::default());
    let shutdown = tokio_util::sync::CancellationToken::new();

    let started = retention::spawn(
        db.clone(),
        shutdown.clone(),
        sink.clone(),
        std::sync::Arc::new(Frozen::default()),
        oxy_surface_core::config::DecisionRetentionConfig::default(),
    );
    assert!(started);

    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let row = loop {
        let row = run(&db, old).await;
        if row.metrics_pruned_at.is_some() && row.detail_pruned_at.is_some() {
            break row;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the fleet job never pruned the old run"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    shutdown.cancel();

    assert_eq!(metric_rows(&db, old).await, 0);
    assert_eq!(sink.deleted(), HashSet::from([old]));
    assert_eq!(
        row.detail_status.as_deref(),
        Some("unavailable: pruned after 90 days")
    );
}
