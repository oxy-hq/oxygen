//! `/api/admin/isolation-agent` — staff queue the isolated agent task.
//!
//! One `isolation_agent` task runs the Claude CLI (`claude -p <prompt>`) in an
//! isolated environment that reaches a model only through the platform's model
//! proxy, with no key in the guest. Its executor is `oxy-server`'s
//! `isolation_agent`; design: `internal-docs/isolation-port.md` ("The model
//! proxy").
//!
//! * `POST /isolation-agent` queues it, when the `isolation_agent` flag is on
//!   for the workspace's org (`409 flag_off` otherwise).
//! * `GET /isolation-agent/{run_id}` reads the run row back, with the
//!   executor's `report` (environment, timings, model calls).
//!
//! No authorization by hand: the nest's capability gate (`PlatformOperate`)
//! admits staff and [`AdminScope`] narrows to the orgs the grant names, so an
//! out-of-scope workspace or run answers the 404 a missing one does.
//!
//! The run stores the prompt (staff-typed, so the run is reproducible), the
//! CLI's bounded output and the call counts. A schedule would queue only a
//! stored prompt a person approved ("who wrote it decides the rest"); no
//! schedule exists yet, so this route is the only way in.

use agentic_core::delegation::TaskSpec;
use agentic_core::run_queue::{NewRootRun, RunQueue};
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use entity::workspaces;
use oxy_access::staff::admin_scope::AdminScope;
use oxy_shared::feature_flags::{FlagScope, ISOLATION_AGENT};
use oxy_surface_core::admin_db::{connect, db_err, error_body};
use sea_orm::{DatabaseConnection, DbErr, EntityTrait, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::isolation_probe::ProbeState;

/// The `kind` of the task and the `source_type` of its run. The persisted
/// task-queue contract: `oxy-server` registers its executor.
pub const ISOLATION_AGENT_KIND: &str = "isolation_agent";

const RUN_NAME: &str = "Isolated agent";
/// The prompt's size cap: it is an argv entry in the guest.
pub const MAX_PROMPT_BYTES: usize = 16 * 1024;
/// The run's wall-clock cap, under the environment's 15 minute TTL.
pub const MAX_TIMEOUT_SECS: u32 = 600;
const MAX_MODEL_BYTES: usize = 128;

fn default_timeout_secs() -> u32 {
    300
}

/// What staff ask for: the task minus the org, which the route derives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IsolationAgentRequest {
    pub workspace_id: Uuid,
    pub prompt: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u32,
}

/// The task's payload, as stored on the queue row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IsolationAgentTask {
    pub workspace_id: Uuid,
    pub org_id: Uuid,
    pub prompt: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u32,
}

impl IsolationAgentRequest {
    pub fn into_task(self, org_id: Uuid) -> IsolationAgentTask {
        IsolationAgentTask {
            workspace_id: self.workspace_id,
            org_id,
            prompt: self.prompt,
            model: self.model,
            timeout_secs: self.timeout_secs,
        }
    }
}

impl IsolationAgentTask {
    /// Whether the bounds hold, and if not, why.
    pub fn validate(&self) -> Result<(), String> {
        if self.prompt.trim().is_empty() {
            return Err("prompt is empty".to_string());
        }
        if self.prompt.len() > MAX_PROMPT_BYTES || self.prompt.contains('\0') {
            return Err(format!(
                "prompt is over {MAX_PROMPT_BYTES} bytes or holds a NUL"
            ));
        }
        if !(1..=MAX_TIMEOUT_SECS).contains(&self.timeout_secs) {
            return Err(format!("timeout_secs is between 1 and {MAX_TIMEOUT_SECS}"));
        }
        if let Some(model) = &self.model
            && (model.is_empty()
                || model.len() > MAX_MODEL_BYTES
                || !model
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b':')))
        {
            return Err("model is a plain model name".to_string());
        }
        Ok(())
    }
}

/// The routes, relative to `/admin/isolation-agent`.
pub fn router() -> Router<ProbeState> {
    Router::new()
        .route("/", post(start))
        .route("/{run_id}", get(read))
}

pub async fn start(
    State(state): State<ProbeState>,
    scope: AdminScope,
    body: Result<Json<IsolationAgentRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), Response> {
    let Json(request) =
        body.map_err(|e| error_body(StatusCode::BAD_REQUEST, "bad_request", Some(e.body_text())))?;
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    let org = org_of_workspace(&db, request.workspace_id, &scope).await?;
    if !state.flags.enabled(ISOLATION_AGENT, FlagScope::Org(org)) {
        return Err(error_body(
            StatusCode::CONFLICT,
            "flag_off",
            Some("isolation_agent is off for this org".into()),
        ));
    }
    let task = request.into_task(org);
    task.validate()
        .map_err(|reason| error_body(StatusCode::BAD_REQUEST, "invalid_agent", Some(reason)))?;
    let run_id = enqueue(&db, state.queue.as_ref(), &task)
        .await
        .map_err(db_err)?;
    tracing::info!(%run_id, workspace_id = %task.workspace_id, "isolation agent queued");
    Ok((StatusCode::ACCEPTED, Json(json!({ "run_id": run_id }))))
}

pub async fn read(scope: AdminScope, Path(run_id): Path<String>) -> Result<Json<Value>, Response> {
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    let run = agentic_runtime::entity::run::Entity::find_by_id(run_id)
        .one(&db)
        .await
        .map_err(db_err)?
        .filter(|r| r.source_type.as_deref() == Some(ISOLATION_AGENT_KIND))
        .ok_or_else(not_found)?;
    org_of_workspace(&db, run.workspace_id, &scope).await?;
    Ok(Json(json!({
        "status": run.task_status,
        "answer": run.answer,
        "metadata": run.metadata,
        // What the executor reported when the run ended: backend, env_id,
        // acquire_ms, release_ms, exit, output sizes and model_calls (the
        // coordinator keeps a task's outcome metadata in `task_metadata`).
        "report": run.task_metadata,
        "error_message": run.error_message,
        "created_at": run.created_at,
        "updated_at": run.updated_at,
    })))
}

fn not_found() -> Response {
    error_body(StatusCode::NOT_FOUND, "not_found", None)
}

/// The org of `workspace`, when the grant reaches it. A missing workspace, one
/// with no org and one outside the grant all answer the same 404.
async fn org_of_workspace(
    db: &DatabaseConnection,
    workspace: Uuid,
    scope: &AdminScope,
) -> Result<Uuid, Response> {
    let org = workspaces::Entity::find_by_id(workspace)
        .one(db)
        .await
        .map_err(db_err)?
        .and_then(|w| w.org_id)
        .ok_or_else(not_found)?;
    scope.require(org).map_err(|_| not_found())?;
    Ok(org)
}

/// Write the run row and its one task together, in one transaction.
async fn enqueue(
    db: &DatabaseConnection,
    queue: &dyn RunQueue<sea_orm::DatabaseTransaction>,
    task: &IsolationAgentTask,
) -> Result<String, DbErr> {
    let run_id = Uuid::new_v4().to_string();
    let run = NewRootRun {
        run_id: run_id.clone(),
        workspace_id: task.workspace_id,
        name: RUN_NAME.to_string(),
        source_type: ISOLATION_AGENT_KIND.to_string(),
        metadata: Some(json!({ "trigger": "staff" })),
        spec: TaskSpec::Custom {
            kind: ISOLATION_AGENT_KIND.to_string(),
            payload: serde_json::to_value(task).map_err(|e| DbErr::Custom(e.to_string()))?,
        },
        policy: None,
    };
    let txn = db.begin().await?;
    queue
        .submit_root(&txn, run)
        .await
        .map_err(|e| DbErr::Custom(e.to_string()))?;
    txn.commit().await?;
    Ok(run_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task() -> IsolationAgentTask {
        IsolationAgentRequest {
            workspace_id: Uuid::nil(),
            prompt: "say hi".into(),
            model: None,
            timeout_secs: 300,
        }
        .into_task(Uuid::nil())
    }

    #[test]
    fn a_plain_task_validates() {
        assert_eq!(task().validate(), Ok(()));
    }

    #[test]
    fn the_bounds_refuse_what_the_guest_must_never_get() {
        let mut t = task();
        t.prompt = "  ".into();
        assert!(t.validate().is_err(), "empty prompt");
        t.prompt = "x".repeat(MAX_PROMPT_BYTES + 1);
        assert!(t.validate().is_err(), "oversized prompt");
        t.prompt = "a\0b".into();
        assert!(t.validate().is_err(), "NUL");
        let mut t = task();
        t.timeout_secs = 0;
        assert!(t.validate().is_err());
        t.timeout_secs = MAX_TIMEOUT_SECS + 1;
        assert!(t.validate().is_err());
        let mut t = task();
        t.model = Some("claude sonnet; rm".into());
        assert!(t.validate().is_err(), "model with spaces");
        t.model = Some("claude-sonnet-4-6".into());
        assert_eq!(t.validate(), Ok(()));
    }

    #[test]
    fn unknown_request_fields_are_refused() {
        let r = serde_json::from_value::<IsolationAgentRequest>(
            json!({"workspace_id": Uuid::nil(), "prompt": "x", "env": {"A": "b"}}),
        );
        assert!(r.is_err());
    }
}
