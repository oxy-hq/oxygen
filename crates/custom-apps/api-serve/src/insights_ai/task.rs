//! The queued task behind every model-written insight: one session's notes, a
//! digest of a window of sessions, or an answer to an admin's question.
//!
//! A `TaskSpec::Custom` of kind [`INSIGHTS_AI_KIND`] on the worker fleet, like
//! the promote checks' notes (`custom_apps_build_checks::ai`): an LLM call is
//! never made inside an HTTP handler. The run id names what is asked, so asking
//! twice finds the run already there instead of paying for a second call.

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskSpec;
use entity::apps;
use sea_orm::{DatabaseConnection, DbErr, SqlErr, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

/// The `TaskSpec::Custom` kind, and the run's `source_type`.
pub const INSIGHTS_AI_KIND: &str = "custom_app_insights_ai";

/// What the model is asked about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Subject {
    /// Timed notes and a summary for one recording, as far as it had reached
    /// when asked: `chunks` is how many it had, so asking again once a live
    /// recording has grown is a new run, and asking again about the same
    /// extent is the same one.
    Session {
        recording_id: String,
        #[serde(default)]
        chunks: u32,
    },
    /// What went wrong across the window's sessions, worst first.
    Digest {
        hours: u32,
        /// The window's start, rounded to the digest cadence: two digests of
        /// the same length asked for in the same window are one run.
        window: i64,
    },
    /// An admin's question about the window's sessions.
    Ask {
        hours: u32,
        question: String,
        /// Each question is its own run.
        ask_id: Uuid,
    },
}

impl Subject {
    /// The kind as stored on the note row.
    pub fn kind(&self) -> &'static str {
        match self {
            Subject::Session { .. } => "session",
            Subject::Digest { .. } => "digest",
            Subject::Ask { .. } => "ask",
        }
    }

    /// What the note row is keyed by within its kind. A digest's names its
    /// length too, so a 7-day digest is never a 24-hour one of the same window.
    pub fn key(&self) -> String {
        match self {
            Subject::Session { recording_id, .. } => recording_id.clone(),
            Subject::Digest { window, hours } => format!("{window}-{hours}h"),
            Subject::Ask { ask_id, .. } => ask_id.to_string(),
        }
    }

    /// What one run is of: the key, and for a session the extent asked about.
    fn run_key(&self) -> String {
        match self {
            Subject::Session {
                recording_id,
                chunks,
            } => format!("{recording_id}@{chunks}"),
            _ => self.key(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InsightsAiTask {
    pub app_id: Uuid,
    pub app_slug: String,
    pub org_id: Uuid,
    pub workspace_id: Uuid,
    /// `/customer-apps/<org>/<app>/`: what a recorded URL is stripped of.
    pub base_path: String,
    pub environment: String,
    pub subject: Subject,
}

impl InsightsAiTask {
    pub fn of(app: &apps::Model, org_slug: &str, environment: &str, subject: Subject) -> Self {
        Self {
            app_id: app.id,
            app_slug: app.slug.clone(),
            org_id: app.org_id,
            workspace_id: app.project_id,
            base_path: format!("/customer-apps/{org_slug}/{}/", app.slug),
            environment: environment.to_string(),
            subject,
        }
    }

    pub fn run_id(&self) -> String {
        format!(
            "{INSIGHTS_AI_KIND}:{}:{}:{}:{}",
            self.app_id,
            self.environment,
            self.subject.kind(),
            self.subject.run_key()
        )
    }

    pub fn spec(&self) -> Result<TaskSpec, serde_json::Error> {
        Ok(TaskSpec::Custom {
            kind: INSIGHTS_AI_KIND.to_string(),
            payload: serde_json::to_value(self)?,
        })
    }

    pub fn from_spec(spec: &TaskSpec) -> Result<Self, String> {
        match spec {
            TaskSpec::Custom { kind, payload } if kind == INSIGHTS_AI_KIND => {
                serde_json::from_value(payload.clone())
                    .map_err(|e| format!("bad insights task payload: {e}"))
            }
            other => Err(format!("not an insights task: {other:?}")),
        }
    }
}

/// Queue the subject's run. `Ok(false)` when it exists already, whatever its
/// state: [`queue_ask`](super::asking::queue_ask) decides what a repeat ask does.
pub async fn enqueue(db: &DatabaseConnection, task: &InsightsAiTask) -> Result<bool, DbErr> {
    let run_id = task.run_id();
    let spec = task.spec().map_err(|e| DbErr::Custom(e.to_string()))?;
    let txn = db.begin().await?;
    let inserted = agentic_runtime::crud::insert_run(
        &txn,
        &run_id,
        &format!(
            "Session insights ({}) for {}",
            task.subject.kind(),
            task.app_slug
        ),
        None,
        INSIGHTS_AI_KIND,
        Some(json!({
            "app_id": task.app_id,
            "app_slug": task.app_slug,
            "environment": task.environment,
            "kind": task.subject.kind(),
        })),
        task.workspace_id,
    )
    .await;
    match inserted {
        Ok(()) => {}
        Err(e) if matches!(e.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) => {
            txn.rollback().await?;
            return Ok(false);
        }
        Err(e) => return Err(e),
    }
    oxy_airconductor::crud::enqueue_task(
        &txn,
        &run_id,
        &run_id,
        None,
        &spec,
        None,
        TaskScope::Global,
    )
    .await?;
    txn.commit().await?;
    tracing::info!(app_id = %task.app_id, %run_id, "session insights queued");
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(subject: Subject) -> InsightsAiTask {
        InsightsAiTask {
            app_id: Uuid::from_u128(1),
            app_slug: "store-ops".into(),
            org_id: Uuid::from_u128(2),
            workspace_id: Uuid::from_u128(3),
            base_path: "/customer-apps/acme/store-ops/".into(),
            environment: "production".into(),
            subject,
        }
    }

    #[test]
    fn the_spec_round_trips() {
        let t = task(Subject::Session {
            recording_id: "r1".into(),
            chunks: 3,
        });
        assert_eq!(InsightsAiTask::from_spec(&t.spec().unwrap()).unwrap(), t);
    }

    #[test]
    fn asking_for_the_same_thing_twice_is_one_run() {
        let a = task(Subject::Digest {
            hours: 24,
            window: 100,
        });
        let b = task(Subject::Digest {
            hours: 24,
            window: 100,
        });
        assert_eq!(a.run_id(), b.run_id());
        let c = task(Subject::Digest {
            hours: 24,
            window: 200,
        });
        assert_ne!(a.run_id(), c.run_id());
        let s = task(Subject::Session {
            recording_id: "r1".into(),
            chunks: 3,
        });
        assert!(s.run_id().ends_with(":production:session:r1@3"));
    }

    /// The reviewer's two collisions: a 7-day digest in the window of a 24-hour
    /// one, and a live recording asked about again once it has grown.
    #[test]
    fn a_longer_window_or_a_grown_recording_is_a_new_run() {
        let day = task(Subject::Digest {
            hours: 24,
            window: 100,
        });
        let week = task(Subject::Digest {
            hours: 168,
            window: 100,
        });
        assert_ne!(day.run_id(), week.run_id());
        assert_ne!(day.subject.key(), week.subject.key());
        let early = task(Subject::Session {
            recording_id: "r1".into(),
            chunks: 24,
        });
        let later = task(Subject::Session {
            recording_id: "r1".into(),
            chunks: 480,
        });
        assert_ne!(early.run_id(), later.run_id());
        // The notes stay one recording's, whichever extent wrote them last.
        assert_eq!(early.subject.key(), later.subject.key());
    }

    /// A task queued before `chunks` existed still reads.
    #[test]
    fn a_session_task_from_before_its_extent_still_reads() {
        let old: Subject =
            serde_json::from_value(json!({ "kind": "session", "recording_id": "r1" })).unwrap();
        assert_eq!(
            old,
            Subject::Session {
                recording_id: "r1".into(),
                chunks: 0
            }
        );
    }

    #[test]
    fn another_kind_of_task_is_refused() {
        let other = TaskSpec::Custom {
            kind: "x".into(),
            payload: json!({}),
        };
        assert!(InsightsAiTask::from_spec(&other).is_err());
    }
}
