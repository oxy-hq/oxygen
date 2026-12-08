//! A platform input (`empirical`) read through a fake series reader, run end to end: what
//! the run's `input_notes` say, and what a resume can and cannot know about them.

use oxy_api_decision::decision::inputs::SeriesQuery;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agentic_core::delegation::TaskOutcome;
use chrono::{Duration, NaiveDateTime, Utc};
use oxy_api_decision::decision::Mode;
use oxy_api_decision::decision::inputs::{SeriesReader, SeriesReaders};
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use serde_json::Value;

use super::fake::Script;
use super::harness::{executor, payload, row, run, setup};
use super::seed::{self, World};

/// Demand of every entity: -1 on even days back, 5 on odd ones, for 70 days to yesterday.
struct Demand;

#[async_trait::async_trait]
impl SeriesReader for Demand {
    async fn series(
        &self,
        q: SeriesQuery<'_>,
    ) -> Result<BTreeMap<String, Vec<(NaiveDateTime, f64)>>, String> {
        let SeriesQuery {
            measure,
            time_dimension: _,
            entity_key: _,
            granularity: _,
            period: (start, end),
            filter: _,
        } = q;
        assert_eq!(measure, "sales.units");
        let today = Utc::now().date_naive().and_hms_opt(0, 0, 0).unwrap();
        let rows: Vec<_> = (1..=70)
            .map(|k| {
                (
                    today - Duration::days(k),
                    if k % 2 == 0 { -1.0 } else { 5.0 },
                )
            })
            .filter(|(t, _)| *t >= start && *t < end)
            .collect();
        Ok(["A", "B"].map(|e| (e.to_string(), rows.clone())).into())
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

fn readers() -> SeriesReaders {
    Arc::new(|_| Box::new(Demand))
}

/// The seeded decision with `demand` read from the semantic layer instead of `sampler`.
pub(super) async fn empirical_demand(db: &DatabaseConnection, w: &World) {
    let mut def = seed::definition();
    def["inputs"]["demand"] = serde_json::json!({
        "source": "empirical",
        "measure": "sales.units",
        "time_dimension": "sales.day",
    });
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE decision_definitions SET definition = $1 WHERE revision_id = $2 AND name = $3",
        [def.into(), w.revision.into(), seed::DECISION.into()],
    ))
    .await
    .expect("use an empirical input");
}

async fn notes(db: &DatabaseConnection, run_id: uuid::Uuid) -> Value {
    let r = row(db, run_id).await;
    assert_eq!(r.status, "done", "error: {:?}", r.error);
    r.input_notes
        .expect("a run with a platform input has notes")["demand"]
        .clone()
}

/// Review I2: a resumed attempt loads the batches an earlier one saved without drawing
/// them, so its negative-draw count would be short. It says it does not know rather than
/// report the shortfall as the count.
#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_negative_draws_after_a_resume_are_flagged_partial() {
    let (db, w) = setup().await;
    empirical_demand(&db, &w).await;
    let straight = seed::queue(&db, &w, "optimize").await;
    let x = executor(&db, &Arc::new(Script::default())).with_series_readers(readers());
    let outcome = run(&x, &payload(&w, straight, Mode::Optimize)).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    let whole = notes(&db, straight).await;
    assert!(whole["negative_draws"].as_u64().unwrap() > 0, "{whole}");
    assert!(whole.get("negative_draws_partial").is_none(), "{whole}");

    let run_id = seed::queue(&db, &w, "optimize").await;
    let p = payload(&w, run_id, Mode::Optimize);
    let crashing = executor(&db, &Arc::new(Script::default()))
        .with_series_readers(readers())
        .crash_after_saved_batches(2);
    run(&crashing, &p).await;
    let x = executor(&db, &Arc::new(Script::default())).with_series_readers(readers());
    let outcome = run(&x, &p).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    let resumed = notes(&db, run_id).await;
    assert!(resumed["negative_draws"].is_null(), "{resumed}");
    assert_eq!(resumed["negative_draws_partial"], true, "{resumed}");
}

/// Counts the reads it is asked for, and answers none.
struct Counting(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl SeriesReader for Counting {
    async fn series(
        &self,
        q: SeriesQuery<'_>,
    ) -> Result<BTreeMap<String, Vec<(NaiveDateTime, f64)>>, String> {
        let SeriesQuery {
            measure: _,
            time_dimension: _,
            entity_key: _,
            granularity: _,
            period: _,
            filter: _,
        } = q;
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(BTreeMap::new())
    }

    async fn attribute(
        &self,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<BTreeMap<String, String>, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(BTreeMap::new())
    }
}

/// Review I6: platform-input work over the cap is refused before a single series is read.
/// The engine's 2 entities × 4 scenarios × 4 steps × 2 candidates = 64 cells fit the cap of
/// 100; reading `demand`'s 60 days (8 weeks + the horizon) for 2 entities does not.
#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_input_work_over_the_cap_is_refused_before_any_read() {
    let (db, w) = setup().await;
    empirical_demand(&db, &w).await;
    let run_id = seed::queue(&db, &w, "evaluate").await;
    let mut p = payload(&w, run_id, Mode::Evaluate);
    p.candidates = vec![serde_json::Map::from_iter([("ship_qty".into(), 8.into())])];
    p.budgets.max_cells = Some(100);
    let reads = Arc::new(AtomicUsize::new(0));
    let counting = reads.clone();
    let readers: SeriesReaders = Arc::new(move |_| Box::new(Counting(counting.clone())));
    let script = Arc::new(Script::default());
    let x = executor(&db, &script).with_series_readers(readers);
    let outcome = run(&x, &p).await;
    assert!(matches!(outcome, TaskOutcome::Failed(_)), "{outcome:?}");
    let error = row(&db, run_id).await.error.unwrap();
    assert!(
        error.contains("2 entities × 60 buckets read = 120 cells, over the budget of 100"),
        "{error}"
    );
    assert_eq!(reads.load(Ordering::SeqCst), 0, "no series was read");
    assert_eq!(script.calls(), 0, "the module was never called");
}
