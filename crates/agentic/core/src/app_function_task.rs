//! The payload of a queued custom-app function run:
//! `TaskSpec::Custom { kind: "app_function", payload }`.
//!
//! Written here (a cron fire, `enqueue_app_function_job` for a run-now or a
//! webhook) and read by the host's `AppFunctionTaskExecutor`. It was untyped
//! JSON that each side built and picked apart by hand, which is how a field one
//! side adds becomes a field the other side silently ignores.
//!
//! **`environment` is the field that must never be silently ignored.** Custom
//! apps gain non-production environments
//! (`internal-docs/2026-09-10-custom-app-environments-design.md` §3.4): a
//! staging schedule or webhook enqueues a task for its environment, and a
//! worker that dropped the field would run that staging task against
//! production. So the reader that knows the field shipped a release **before**
//! any writer set it, and the reader refuses any environment it cannot run.
//! One writer sets it now: `scheduler::enqueue_app_function_job_in`, for a
//! check run a staff caller asked for in a named environment. Every other
//! task — cron fires, Run now, webhooks — still carries `None` (production).
//!
//! Wire-compatible both ways. Absent optional fields are omitted rather than
//! written as `null`, which readers of the untyped payload already treated the
//! same, and a payload written before this type existed deserializes into it.

use serde::{Deserialize, Serialize};

/// The `kind` of the `TaskSpec::Custom` that carries an [`AppFunctionTask`].
pub const APP_FUNCTION_KIND: &str = "app_function";

/// One queued custom-app function run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppFunctionTask {
    /// The app's id, as a string (the scheduler is entity-free).
    pub app_id: String,
    pub function_name: String,
    /// What seeded the run: `scheduled`, `manual` or `webhook`. `None` on tasks
    /// queued before the field was carried, which were all cron fires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    /// The function's input params, handed to the isolate as its request body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<serde_json::Value>,
    /// W3C `traceparent` of the request that enqueued the run, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traceparent: Option<String>,
    /// The app environment to run in, as an `app_environments.name`. `None`
    /// means production. Set only by `scheduler::enqueue_app_function_job_in`
    /// — see the module docs for why the reader came first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    /// The id of the scoped token that asked for the run, as a string, when
    /// the host must admit that token again before the run starts (a check a
    /// sandbox agent token queued). `None` for every other task. The host
    /// decides what the id means; nothing here reads it.
    ///
    /// A worker one release behind does not know the field and runs the task
    /// without that second look, on the reach decided when it was queued.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_token_id: Option<String>,
    /// The `app_event_deliveries.id` this run delivers, as a string, when a
    /// published event queued it (`trigger: "event"`, the envelope as
    /// `input`). `None` for every other task. The host decides what the id
    /// means; nothing here reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_delivery_id: Option<String>,
    /// What the app queued with a task for its own function
    /// (`ctx.tasks.enqueue`, `trigger: "task"`): its key, its ref and the run
    /// that queued it, which the run sees as `ctx.task`. `None` for every
    /// other task. A worker one release behind ignores it and runs the task
    /// without `ctx.task`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake: Option<AppFunctionWake>,
}

/// The app's own words on a task it queued for one of its functions: ids, not
/// data (a task row lives in Oxy's Postgres, and org data does not).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppFunctionWake {
    /// The key the task was queued under (1–200 characters).
    pub key: String,
    /// What the enqueue handed over beside the key, at most 200 characters.
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// The function of the same app that queued it.
    pub enqueued_by_function: String,
    /// That run's invocation id, as a string.
    pub enqueued_by_invocation: String,
}

impl AppFunctionTask {
    /// A task for `function_name` of `app_id` with every optional field unset.
    pub fn new(app_id: impl Into<String>, function_name: impl Into<String>) -> Self {
        Self {
            app_id: app_id.into(),
            function_name: function_name.into(),
            trigger: None,
            input: None,
            traceparent: None,
            environment: None,
            credential_token_id: None,
            event_delivery_id: None,
            wake: None,
        }
    }

    /// The JSON the task queue stores.
    pub fn to_payload(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("AppFunctionTask serializes to a JSON object")
    }

    /// Parse a stored payload. An error names what is missing or malformed.
    pub fn from_payload(payload: &serde_json::Value) -> Result<Self, String> {
        serde_json::from_value(payload.clone())
            .map_err(|e| format!("malformed app_function payload: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The shape the cron arm wrote before this type existed.
    #[test]
    fn a_legacy_cron_payload_reads_as_production() {
        let task = AppFunctionTask::from_payload(&json!({
            "app_id": "a1",
            "function_name": "refresh",
            "trigger": "scheduled",
        }))
        .expect("legacy payload parses");
        assert_eq!(task.environment, None);
        assert_eq!(task.trigger.as_deref(), Some("scheduled"));
    }

    /// The shape `enqueue_app_function_job` wrote: explicit `null`s.
    #[test]
    fn a_legacy_job_payload_with_nulls_parses() {
        let task = AppFunctionTask::from_payload(&json!({
            "app_id": "a1",
            "function_name": "refresh",
            "trigger": "manual",
            "input": null,
            "traceparent": null,
        }))
        .expect("legacy payload parses");
        assert_eq!(task.input, None);
        assert_eq!(task.traceparent, None);
        assert_eq!(task.environment, None);
    }

    #[test]
    fn the_environment_is_read_when_present() {
        let task = AppFunctionTask::from_payload(&json!({
            "app_id": "a1",
            "function_name": "refresh",
            "environment": "staging",
        }))
        .expect("parses");
        assert_eq!(task.environment.as_deref(), Some("staging"));
    }

    /// A task's wake rides the payload under `wake`, its ref as `ref`, and a
    /// payload without one reads as no wake.
    #[test]
    fn a_wake_round_trips_and_is_absent_elsewhere() {
        let mut task = AppFunctionTask::new("a1", "run-pipeline");
        task.trigger = Some("task".into());
        task.wake = Some(AppFunctionWake {
            key: "wake:2026-12-18".into(),
            reference: Some("2026-12-18".into()),
            enqueued_by_function: "seal".into(),
            enqueued_by_invocation: "i1".into(),
        });
        let payload = task.to_payload();
        assert_eq!(payload["wake"]["ref"], "2026-12-18");
        assert_eq!(AppFunctionTask::from_payload(&payload).unwrap(), task);
        let plain = AppFunctionTask::from_payload(&json!({
            "app_id": "a1",
            "function_name": "refresh",
        }))
        .unwrap();
        assert_eq!(plain.wake, None);
    }

    /// An old reader looks fields up by name and treats a missing one as
    /// absent, so omitting unset fields is what keeps new payloads readable by
    /// a worker one release behind.
    #[test]
    fn unset_fields_are_omitted_not_null() {
        let mut task = AppFunctionTask::new("a1", "refresh");
        task.trigger = Some("manual".into());
        assert_eq!(
            task.to_payload(),
            json!({ "app_id": "a1", "function_name": "refresh", "trigger": "manual" })
        );
    }

    /// The token a run must be admitted by again rides the payload, and a
    /// payload written before the field existed names none.
    #[test]
    fn the_credential_token_round_trips_and_is_absent_by_default() {
        let mut task = AppFunctionTask::new("a1", "smoke");
        task.credential_token_id = Some("t1".into());
        let read = AppFunctionTask::from_payload(&task.to_payload()).expect("parses");
        assert_eq!(read.credential_token_id.as_deref(), Some("t1"));
        let legacy = AppFunctionTask::from_payload(&json!({
            "app_id": "a1",
            "function_name": "smoke",
        }))
        .expect("parses");
        assert_eq!(legacy.credential_token_id, None);
    }

    /// The delivery an event run answers for rides the payload, and a payload
    /// written before the field existed names none.
    #[test]
    fn the_event_delivery_round_trips_and_is_absent_by_default() {
        let mut task = AppFunctionTask::new("a1", "on-upload");
        task.trigger = Some("event".into());
        task.event_delivery_id = Some("d1".into());
        let read = AppFunctionTask::from_payload(&task.to_payload()).expect("parses");
        assert_eq!(read.event_delivery_id.as_deref(), Some("d1"));
        assert_eq!(
            AppFunctionTask::new("a1", "on-upload").to_payload(),
            json!({ "app_id": "a1", "function_name": "on-upload" })
        );
    }

    #[test]
    fn a_payload_without_an_app_is_refused() {
        assert!(AppFunctionTask::from_payload(&json!({ "function_name": "x" })).is_err());
    }
}
