//! A backfill chunk's run still tells the host when it ends (domain AC0b).
//!
//! The run observers used to be process-wide statics, so a backfill chunk,
//! which builds a `RuntimeState` of its own for its run, still reached them.
//! Now every state carries the observers it was built with, and the chunk's
//! state is built from the drive's `BackfillHost`. This drives one chunk end
//! to end and pins that the observers it was handed hear of its run, done or
//! failed, after its terminal status is written.
//!
//! Requires Docker (or `OXY_DATABASE_URL`); self-skips otherwise.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentic_pipeline::backfill::{create_backfill_range, drive_backfill_range};
use agentic_pipeline::backfill_host::BackfillHost;
use agentic_pipeline::platform::PlatformContext;
use agentic_runtime::airway::backfill::ChunkGranularity;
use agentic_runtime::lifecycle::run_observers::{
    RunDoneObserver, RunFailureObserver, RunObservers, RunSuspendedObserver,
};
use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use sea_orm::DatabaseConnection;

use super::airway_run_test::{TmpWorkspace, test_db};

/// Every run an observer heard of, with the status its row had by then.
struct Heard {
    db: DatabaseConnection,
    ended: Mutex<Vec<(String, Option<String>)>>,
    /// Signalled after each record. The drive learns a chunk ended by polling
    /// the run's status, which the coordinator commits *before* it calls the
    /// observer, so the drive can return while the observer is still running.
    recorded: tokio::sync::Notify,
}

impl Heard {
    async fn record(&self, run_id: &str) {
        let status = agentic_runtime::crud::get_run(&self.db, run_id)
            .await
            .expect("read run")
            .and_then(|r| r.task_status);
        self.ended
            .lock()
            .unwrap()
            .push((run_id.to_string(), status));
        self.recorded.notify_one();
    }

    /// The run observers a drive hands this recorder; no lake write is heard.
    fn observers(self: &Arc<Self>) -> RunObservers {
        RunObservers::new(
            self.clone(),
            self.clone(),
            self.clone(),
            RunObservers::none().lake_writes(),
        )
    }
}

#[async_trait]
impl RunDoneObserver for Heard {
    async fn root_run_done(&self, run_id: &str) {
        self.record(run_id).await;
    }
}

#[async_trait]
impl RunFailureObserver for Heard {
    async fn root_run_failed(&self, run_id: &str) {
        self.record(run_id).await;
    }
}

#[async_trait]
impl RunSuspendedObserver for Heard {
    async fn root_run_suspended(&self, _run_id: &str) {}
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backfill_chunk_run_tells_the_observers_it_was_handed() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };

    let dir = tempfile::tempdir().expect("tempdir");
    let name = format!("backfill_observed_{}", uuid::Uuid::new_v4().simple());
    // A filesystem source over an empty directory: the run ends quickly, done
    // with nothing to load or failed for want of files. Either is an end the
    // host is told of, which is all this pins.
    let yaml = format!(
        r#"
name: {name}
source:
  kind: filesystem
  config:
    base_path: {base}
    pattern: "*.jsonl"
    format: jsonl
    table_name: users
destination:
  kind: memory
  config:
    dataset_name: scratch
resources:
  - users
"#,
        base = dir.path().display()
    );
    let platform: Arc<dyn PlatformContext> = Arc::new(TmpWorkspace {
        root: dir.path().to_path_buf(),
        compiled: Some(yaml),
    });
    let heard = Arc::new(Heard {
        db: db.clone(),
        ended: Mutex::new(Vec::new()),
        recorded: tokio::sync::Notify::new(),
    });
    let host = BackfillHost {
        platform: platform.clone(),
        observers: heard.observers(),
    };

    let from = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
    let to = Utc.with_ymd_and_hms(2026, 2, 1, 0, 0, 0).unwrap();
    let range_id = create_backfill_range(
        &db,
        platform.workspace_id(),
        &format!("{name}.airway.yml"),
        from,
        to,
        ChunkGranularity::Month,
        1,
        None,
        &[],
    )
    .await
    .expect("create range");

    let summary = tokio::time::timeout(
        Duration::from_secs(180),
        drive_backfill_range(&db, host, range_id, None, |_| {}),
    )
    .await
    .expect("the one chunk ends well inside the timeout")
    .expect("drive the range");
    assert_eq!(summary.total, 1, "one month, one chunk");

    // Wait for the condition, not a duration: the observer is called after the
    // terminal status the drive polls for, so it may still be running here.
    let ended = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let ended = heard.ended.lock().unwrap().clone();
            if !ended.is_empty() {
                return ended;
            }
            heard.recorded.notified().await;
        }
    })
    .await
    .unwrap_or_default();
    assert!(
        !ended.is_empty(),
        "the chunk's run ended and the drive's observers were never told"
    );
    for (run_id, status) in &ended {
        assert!(
            matches!(status.as_deref(), Some("done" | "failed" | "timed_out")),
            "the observer is called after {run_id}'s terminal status is written, got {status:?}"
        );
    }
}
