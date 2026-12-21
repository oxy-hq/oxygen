//! The follow-up pass of a viewer's privacy delete (`read::delete_user_replays`),
//! queued by the first pass to run once the index rows still on their way have
//! landed.
//!
//! A recorded chunk's index row reaches ClickHouse through the telemetry sink,
//! which holds it up to its flush interval
//! (`oxy_observability::custom_app_sink::FLUSH_INTERVAL`) on whichever replica
//! took the chunk in, and longer when an insert fails: the batch waits a backoff
//! that doubles up to `MAX_RETRY_BACKOFF`. So a chunk sent just before a delete
//! is indexed after it, and without this pass the person comes back with a
//! recording whose bytes are gone. Each round removes what the server had taken
//! in by the first pass (`forget::forget_received_by`), and there are two
//! ([`round_wait`]): one after two flush intervals, which clears the usual case
//! quickly, and one ten minutes on, past the backoff of several failed inserts.
//! A ClickHouse write outage longer than that holds rows in the sink until it
//! ends; a row it releases after the last round is not caught.
//!
//! Each round also drops the notes about every recording the first pass
//! deleted (`recording_ids`), even when it finds no late chunk: a model run that
//! read one of them before the delete may have stored its note after the first
//! pass cleared the notes.
//!
//! A `TaskSpec` on the worker fleet rather than a wait in the handler: the
//! admin's answer does not hang on it, and a replica restart does not lose it.
//! Retried on any failure, an unknown kind on an older worker mid-deploy
//! included: every step is idempotent. The worker side is
//! [`super::forget_executor`].

use std::time::Duration;

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::{BackoffStrategy, RetryPolicy, TaskPolicy, TaskSpec};
use agentic_runtime::crud::insert_run;
use chrono::{DateTime, Utc};
use entity::apps;
use oxy_airconductor::crud::queue::enqueue_task_at;
use oxy_observability::custom_app_sink::FLUSH_INTERVAL;
use oxy_observability::{AppKey, SessionInsightsStore};
use sea_orm::{DatabaseConnection, DbErr, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

/// The `TaskSpec::Custom` kind, and the run's `source_type`.
pub const REPLAY_FORGET_KIND: &str = "custom_app_replay_forget";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayForgetTask {
    pub org_id: Uuid,
    pub app_id: Uuid,
    pub app_slug: String,
    pub workspace_id: Uuid,
    pub user_id: String,
    /// When the first pass finished, on the server's clock: the pass takes the
    /// chunks taken in at or before it, and leaves what the person recorded after.
    pub received_by_ms: i64,
    /// Which follow-up round this is, from 1 ([`round_wait`]).
    pub round: u8,
    /// The recordings the first pass deleted, whose notes every round drops
    /// again. Empty for a task queued before rounds carried them.
    #[serde(default)]
    pub recording_ids: Vec<String>,
}

/// The follow-up rounds of one delete.
pub const ROUNDS: u8 = 2;

/// How long after the first pass a round runs. The first: two flush intervals,
/// by when a row whose insert went through has landed. The last: ten minutes,
/// more than a flush plus four retries at the sink's longest backoff.
pub fn round_wait(round: u8) -> Duration {
    match round {
        1 => FLUSH_INTERVAL * 2,
        _ => Duration::from_secs(10 * 60),
    }
}

impl ReplayForgetTask {
    /// Every follow-up round of one first pass, which deleted the chunks of
    /// `recording_ids`.
    pub fn rounds(
        app: &apps::Model,
        user_id: &str,
        received_by_ms: i64,
        recording_ids: Vec<String>,
    ) -> Vec<Self> {
        (1..=ROUNDS)
            .map(|round| Self {
                org_id: app.org_id,
                app_id: app.id,
                app_slug: app.slug.clone(),
                workspace_id: app.project_id,
                user_id: user_id.to_string(),
                received_by_ms,
                round,
                recording_ids: recording_ids.clone(),
            })
            .collect()
    }

    /// Run this round: the notes about the recordings the first pass deleted,
    /// then what arrived late (`super::forget::forget_received_by`). How many
    /// late chunks it found.
    pub async fn forget(&self, store: &dyn SessionInsightsStore) -> Result<usize, String> {
        let (org_id, app_id) = (self.org_id.to_string(), self.app_id.to_string());
        let app = AppKey {
            org_id: &org_id,
            app_id: &app_id,
        };
        super::forget::forget_notes_of(store, app, &self.recording_ids).await?;
        super::forget::forget_received_by(store, app, &self.user_id, self.received_by_ms).await
    }

    pub fn run_id(&self) -> String {
        format!(
            "{REPLAY_FORGET_KIND}:{}:{}:{}:r{}",
            self.app_id, self.user_id, self.received_by_ms, self.round
        )
    }

    /// When the round may run ([`round_wait`] after the first pass).
    pub fn due(&self) -> DateTime<Utc> {
        let first_pass = DateTime::from_timestamp_millis(self.received_by_ms).unwrap_or_default();
        first_pass + round_wait(self.round)
    }

    pub fn spec(&self) -> Result<TaskSpec, serde_json::Error> {
        Ok(TaskSpec::Custom {
            kind: REPLAY_FORGET_KIND.to_string(),
            payload: serde_json::to_value(self)?,
        })
    }

    pub fn from_spec(spec: &TaskSpec) -> Result<Self, String> {
        match spec {
            TaskSpec::Custom { kind, payload } if kind == REPLAY_FORGET_KIND => {
                serde_json::from_value(payload.clone())
                    .map_err(|e| format!("bad recording delete payload: {e}"))
            }
            other => Err(format!("not a recording delete task: {other:?}")),
        }
    }
}

fn policy() -> TaskPolicy {
    TaskPolicy {
        retry: Some(RetryPolicy {
            max_retries: 6,
            backoff: BackoffStrategy::Exponential {
                initial_delay_ms: Duration::from_secs(30).as_millis() as u64,
                max_delay_ms: Duration::from_secs(10 * 60).as_millis() as u64,
            },
            retry_on: Vec::new(),
        }),
        fallback_targets: Vec::new(),
    }
}

/// Queue every round in one transaction: all of them, or none.
pub async fn enqueue(db: &DatabaseConnection, rounds: &[ReplayForgetTask]) -> Result<(), DbErr> {
    let txn = db.begin().await?;
    for task in rounds {
        let run_id = task.run_id();
        let spec = task.spec().map_err(|e| DbErr::Custom(e.to_string()))?;
        insert_run(
            &txn,
            &run_id,
            &format!(
                "Recording delete follow-up {}/{ROUNDS} for {}",
                task.round, task.app_slug
            ),
            None,
            REPLAY_FORGET_KIND,
            Some(json!({ "app_id": task.app_id, "app_slug": task.app_slug, "round": task.round })),
            task.workspace_id,
        )
        .await?;
        enqueue_task_at(
            &txn,
            &run_id,
            &run_id,
            None,
            &spec,
            Some(&policy()),
            TaskScope::Global,
            task.due().fixed_offset(),
        )
        .await?;
    }
    txn.commit().await
}

/// Queue the follow-up of a first pass that has just finished, which deleted
/// the chunks of `recording_ids`. `false` when it could not be: the admin is
/// told to delete again (`super::forget::answer_of`), since the recordings are
/// gone but a chunk still on its way would bring the person back.
pub(crate) async fn queue_follow_up(
    app: &apps::Model,
    user_id: &str,
    recording_ids: Vec<String>,
) -> bool {
    let rounds =
        ReplayForgetTask::rounds(app, user_id, Utc::now().timestamp_millis(), recording_ids);
    let queued = match oxy_platform::db::establish_connection().await {
        Ok(db) => enqueue(&db, &rounds).await,
        Err(e) => Err(DbErr::Custom(e.to_string())),
    };
    if let Err(e) = &queued {
        tracing::warn!(app_id = %app.id, "recording delete follow-up not queued: {e}");
    }
    queued.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_observability::custom_app_sink::MAX_RETRY_BACKOFF;

    fn task() -> ReplayForgetTask {
        ReplayForgetTask {
            org_id: Uuid::from_u128(1),
            app_id: Uuid::from_u128(2),
            app_slug: "store-ops".into(),
            workspace_id: Uuid::from_u128(3),
            user_id: "15f05943-0c5d-4edf-b74b-c2a52f86bfdc".into(),
            received_by_ms: 1_700_000_000_000,
            round: 1,
            recording_ids: vec!["a0000000-0000-4000-8000-000000000001".into()],
        }
    }

    #[test]
    fn the_spec_round_trips() {
        let t = task();
        assert_eq!(ReplayForgetTask::from_spec(&t.spec().unwrap()).unwrap(), t);
        let other = TaskSpec::Custom {
            kind: "x".into(),
            payload: json!({}),
        };
        assert!(ReplayForgetTask::from_spec(&other).is_err());
    }

    /// A round queued before rounds named their recordings still reads, with
    /// none to clear notes for.
    #[test]
    fn a_round_from_before_recording_ids_still_reads() {
        let mut payload = serde_json::to_value(task()).unwrap();
        payload.as_object_mut().unwrap().remove("recording_ids");
        let spec = TaskSpec::Custom {
            kind: REPLAY_FORGET_KIND.into(),
            payload,
        };
        let old = ReplayForgetTask::from_spec(&spec).unwrap();
        assert!(old.recording_ids.is_empty());
    }

    /// The first round once two sink flushes have passed; the last past the
    /// backoff of several failed inserts, so a row the sink retried still lands
    /// before it.
    #[test]
    fn the_rounds_wait_out_the_sink() {
        let waited = |round: u8| {
            let t = ReplayForgetTask { round, ..task() };
            t.due().timestamp_millis() - t.received_by_ms
        };
        assert_eq!(waited(1), 2 * FLUSH_INTERVAL.as_millis() as i64);
        let several_failed_inserts = FLUSH_INTERVAL + MAX_RETRY_BACKOFF * 4;
        assert!(waited(ROUNDS) > several_failed_inserts.as_millis() as i64);
        assert!(waited(ROUNDS) > waited(1));
    }

    /// Two deletes of one person, and the rounds of one, are each their own run.
    #[test]
    fn each_delete_and_round_is_its_own_run() {
        let a = task();
        let b = ReplayForgetTask {
            received_by_ms: a.received_by_ms + 1,
            ..task()
        };
        let a2 = ReplayForgetTask { round: 2, ..task() };
        assert_ne!(a.run_id(), b.run_id());
        assert_ne!(a.run_id(), a2.run_id());
        assert!(a.run_id().starts_with("custom_app_replay_forget:"));
    }

    /// Retried on any failure: an older worker mid-deploy fails it as an
    /// unknown kind, and a ClickHouse hiccup must not strand a privacy delete.
    #[test]
    fn every_failure_is_retried() {
        let retry = policy().retry.expect("a retry policy");
        assert!(retry.max_retries >= 3);
        assert!(retry.retry_on.is_empty());
    }

    /// A store holding nothing that arrived late, which keeps the notes the
    /// round asked it to drop.
    #[derive(Default)]
    struct NothingLate {
        notes_dropped: std::sync::Mutex<Vec<Vec<String>>>,
    }

    mod fake {
        use oxy_observability::*;
        use oxy_shared::errors::OxyError;

        #[async_trait::async_trait]
        impl SessionInsightsStore for super::NothingLate {
            async fn insert_replay_chunks(
                &self,
                _: Vec<CustomAppReplayChunkRecord>,
            ) -> Result<(), OxyError> {
                Ok(())
            }
            async fn list_replays(&self, _: &ReplayQuery) -> Result<Vec<ReplaySummary>, OxyError> {
                Ok(Vec::new())
            }
            async fn replay_facets(&self, _: &ReplayQuery) -> Result<ReplayFacets, OxyError> {
                Ok(ReplayFacets::default())
            }
            async fn replay_forms(&self, _: &FormQuery) -> Result<Vec<FormSummary>, OxyError> {
                Ok(Vec::new())
            }
            async fn replay_form_fields(
                &self,
                _: &FormQuery,
            ) -> Result<Vec<FormFieldStats>, OxyError> {
                Ok(Vec::new())
            }
            async fn get_replay_chunks(
                &self,
                _: AppKey<'_>,
                _: &str,
                _: Option<i64>,
            ) -> Result<Vec<ReplayChunkRef>, OxyError> {
                Ok(Vec::new())
            }
            async fn replay_keys_for_user(
                &self,
                _: AppKey<'_>,
                _: &str,
                _: Option<i64>,
            ) -> Result<Vec<String>, OxyError> {
                Ok(Vec::new())
            }
            async fn purge_deleted_rows(&self) -> Result<(), OxyError> {
                Ok(())
            }
            async fn delete_replay_rows_for_user(
                &self,
                _: AppKey<'_>,
                _: &str,
                _: Option<i64>,
            ) -> Result<(), OxyError> {
                Ok(())
            }
            async fn heatmap(&self, _: &HeatmapQuery) -> Result<HeatmapData, OxyError> {
                Ok(HeatmapData::default())
            }
            async fn heatmap_screens(
                &self,
                _: &HeatmapQuery,
            ) -> Result<Vec<HeatmapScreen>, OxyError> {
                Ok(Vec::new())
            }
            async fn live_replays(
                &self,
                _: AppKey<'_>,
                _: &str,
            ) -> Result<Vec<LiveReplay>, OxyError> {
                Ok(Vec::new())
            }
            async fn apps_with_recent_replays(
                &self,
                _: u32,
            ) -> Result<Vec<(String, String, String)>, OxyError> {
                Ok(Vec::new())
            }
            async fn insert_insight_note(&self, _: InsightNoteRecord) -> Result<(), OxyError> {
                Ok(())
            }
            async fn get_insight_notes(
                &self,
                _: &InsightNoteQuery<'_>,
            ) -> Result<Vec<InsightNote>, OxyError> {
                Ok(Vec::new())
            }
            async fn delete_insight_notes_for_recordings(
                &self,
                _: AppKey<'_>,
                recording_ids: &[String],
            ) -> Result<(), OxyError> {
                self.notes_dropped
                    .lock()
                    .unwrap()
                    .push(recording_ids.to_vec());
                Ok(())
            }
        }
    }

    /// A model run that read a recording before the delete stored its note
    /// after the first pass cleared the notes. Nothing arrived late, so the
    /// round finds no chunk; it still drops the notes about the recordings the
    /// first pass deleted. (It used to return at "no keys" and leave them.)
    #[tokio::test]
    async fn a_round_with_no_late_chunk_still_drops_the_notes() {
        let store = NothingLate::default();
        assert_eq!(task().forget(&store).await, Ok(0));
        assert_eq!(
            *store.notes_dropped.lock().unwrap(),
            vec![vec!["a0000000-0000-4000-8000-000000000001".to_string()]]
        );
        let mut old = task();
        old.recording_ids.clear();
        let quiet = NothingLate::default();
        assert_eq!(old.forget(&quiet).await, Ok(0));
        assert!(quiet.notes_dropped.lock().unwrap().is_empty());
    }
}
