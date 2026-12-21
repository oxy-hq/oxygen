//! `ctx.tasks.hold({ reason?, forSeconds? })`, `ctx.tasks.release()` and
//! `ctx.tasks.held()`: the calling run's app environment holds its own queued
//! work (`internal-docs/2026-12-21-app-task-groups-design.md` §3.2).
//!
//! While held, no queued run of the app environment starts: tasks, cron
//! fires, Run now, event deliveries and webhooks wait, queued and untouched,
//! and spend no attempt. Runs in flight finish. A route call is not queued,
//! so it is never held. Releasing starts the backlog within a tick. The hold
//! is a row of `agentic_queue_pauses` with scope `app`
//! (`agentic_runtime::app_hold`); the run selections honour it.
//!
//! **Who may hold:** the app itself, from any function that is not
//! `readOnly` (the broker refuses `hold` and `release` there; `held` is a
//! read). There is no app or environment argument: the hold is always on the
//! caller's own app environment, so a sandbox holds only itself.
//!
//! **What the row keeps** is ids and who/when: the app environment, the
//! function and invocation that held it, when, until when, and `reason`, a
//! label of at most [`MAX_HOLD_REASON_CHARS`] characters, as a task's `ref`
//! is. Not the app's data.
//!
//! **Answers:** `hold` and `held` answer `{ held: true, reason, since,
//! until? }` (`since` and `until` RFC 3339; `until` absent for a hold with no
//! end), or `held` answers `{ held: false }`; `release` answers
//! `{ released }`, whether a hold was in force. A `hold` while held renews
//! it: the new reason and end replace the old, and `since` is kept.

use serde_json::{Map, Value, json};

use super::{HostError, ProjectFunctionHost};
use agentic_runtime::app_hold::{self, AppHold};

/// The most characters a hold's `reason` may have: a label, like a task's
/// `ref` (`tasks_op::MAX_TASK_REF_CHARS`).
pub const MAX_HOLD_REASON_CHARS: usize = 200;
/// The shortest `forSeconds`: a minute, as for a staff pause.
pub const MIN_HOLD_SECS: u64 = 60;
/// The longest `forSeconds`: a week, as for a staff pause. A hold with no
/// `forSeconds` lasts until released.
pub const MAX_HOLD_SECS: u64 = 604_800;

fn bad(why: impl std::fmt::Display) -> HostError {
    HostError::backend(format!("TaskBadRequest: {why}"))
}

fn refused(why: impl std::fmt::Display) -> HostError {
    HostError::backend(format!("TaskRefused: {why}"))
}

/// The platform failed: the cause is logged, never handed to the app.
fn unavailable(op: &str, cause: impl std::fmt::Display) -> HostError {
    tracing::error!(error = %cause, op, "ctx.tasks hold failed on the platform side");
    HostError::backend(format!(
        "TaskUnavailable: ctx.tasks.{op} could not reach the queue; try again"
    ))
}

/// What one `ctx.tasks.hold` asks, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldRequest {
    pub reason: String,
    pub for_secs: Option<i64>,
}

/// Read and check a hold's arguments: `{ reason?, forSeconds? }`, both optional.
pub fn read_hold_request(payload: &Value) -> Result<HoldRequest, HostError> {
    let empty = Map::new();
    let object = match payload {
        Value::Null => &empty,
        Value::Object(object) => object,
        _ => return Err(bad("ctx.tasks.hold takes { reason?, forSeconds? }")),
    };
    let reason = match object.get("reason") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.trim().to_string(),
        Some(_) => return Err(bad("`reason` must be a string")),
    };
    let chars = reason.chars().count();
    if chars > MAX_HOLD_REASON_CHARS {
        return Err(bad(format!(
            "`reason` is {chars} characters; the limit is {MAX_HOLD_REASON_CHARS}. A hold carries a label, not data"
        )));
    }
    let for_secs = match object.get("forSeconds") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_u64()
                .filter(|s| (MIN_HOLD_SECS..=MAX_HOLD_SECS).contains(s))
                .and_then(|s| i64::try_from(s).ok())
                .ok_or_else(|| {
                    bad(format!(
                        "`forSeconds` must be a whole number from {MIN_HOLD_SECS} to {MAX_HOLD_SECS} (a minute to a week); leave it out to hold until released"
                    ))
                })?,
        ),
    };
    Ok(HoldRequest { reason, for_secs })
}

/// The app's view of a hold in force.
pub fn hold_answer(hold: &AppHold) -> Value {
    let mut answer = json!({
        "held": true,
        "reason": hold.reason,
        "since": hold.since.to_rfc3339(),
    });
    if let Some(until) = hold.until {
        answer["until"] = Value::String(until.to_rfc3339());
    }
    answer
}

impl ProjectFunctionHost {
    /// This run's app environment, as a hold's target.
    fn hold_scope(&self) -> String {
        let environment = self.policy.environment().name();
        app_hold::app_scope(&self.app_id.to_string(), Some(&environment))
    }

    /// `ctx.tasks.hold / release / held`; see the module docs.
    pub(super) async fn serve_tasks_hold(
        &self,
        op: String,
        payload: Value,
    ) -> Result<Value, HostError> {
        let writes = op != "held";
        if writes && self.reads_only {
            return Err(refused(format!(
                "a read-only function or a decision model's loader cannot ctx.tasks.{op}"
            )));
        }
        let scope = self.hold_scope();
        match op.as_str() {
            "hold" => {
                let request = read_hold_request(&payload)?;
                let held_by = format!(
                    "fn:{}/{}",
                    self.identity.function_name, self.identity.invocation_id
                );
                let hold = app_hold::hold(
                    &self.db,
                    &scope,
                    &request.reason,
                    &held_by,
                    request.for_secs,
                )
                .await
                .map_err(|e| unavailable(&op, e))?;
                Ok(hold_answer(&hold))
            }
            "release" => {
                let released = app_hold::release(&self.db, &scope)
                    .await
                    .map_err(|e| unavailable(&op, e))?;
                Ok(json!({ "released": released }))
            }
            "held" => {
                let hold = app_hold::held(&self.db, &scope)
                    .await
                    .map_err(|e| unavailable(&op, e))?;
                Ok(hold.map_or_else(|| json!({ "held": false }), |h| hold_answer(&h)))
            }
            other => Err(bad(format!("ctx.tasks has no `{other}`"))),
        }
    }
}

#[cfg(test)]
#[path = "tasks_hold_op_tests.rs"]
mod tests;
