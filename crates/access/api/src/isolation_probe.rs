//! `/api/admin/isolation-probe` — the staff isolation probe.
//!
//! Staff queue one `isolation_probe` task for a workspace and read its run
//! back. The task (its executor is `oxy-server`'s `isolation_probe`) acquires
//! an isolated environment through the isolation port, runs a command in it
//! and records timings. Design: `internal-docs/isolation-port.md`.
//!
//! * `POST /isolation-probe` queues it, when the `isolation_probe` flag is on
//!   for the workspace's org (`409 flag_off` otherwise).
//! * `GET /isolation-probe/{run_id}` reads the run row back, with the
//!   executor's `report` (the timings).
//!
//! No authorization by hand: the nest's capability gate (`PlatformOperate`,
//! [`crate::admin_nests`]) admits staff, and [`AdminScope`] narrows to the
//! orgs the grant names, so an out-of-scope workspace or run answers the 404
//! a missing one does. The probe stores only timings, byte counts, exit
//! statuses and at most a 2 KiB stderr tail of the staff-supplied command:
//! platform diagnostics, not org data.

use std::sync::Arc;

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
use oxy_shared::feature_flags::{FeatureFlags, FlagScope, ISOLATION_PROBE};
use oxy_surface_core::admin_db::{connect, db_err, error_body};
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr, EntityTrait, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

/// The `kind` of the probe's task and the `source_type` of its run. The
/// persisted task-queue contract: `oxy-server` registers its executor and
/// refuses a seam that claims it (`driver_tasks::root_kinds`).
pub const ISOLATION_PROBE_KIND: &str = "isolation_probe";

const RUN_NAME: &str = "Isolation probe";
const MAX_STDIN_BYTES: u32 = 64 * 1024 * 1024;
const MAX_EXECS: u8 = 10;
const MAX_TIMEOUT_SECS: u32 = 900;
const MAX_ARGV: usize = 64;
const MAX_ARG_BYTES: usize = 4096;

/// The weakest isolation boundary the probe accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MinLevel {
    /// A microVM, or the probe is refused.
    #[default]
    Microvm,
    /// A child process is enough (dev and tests).
    Process,
}

impl MinLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            MinLevel::Microvm => "microvm",
            MinLevel::Process => "process",
        }
    }
}

fn default_stdin_bytes() -> u32 {
    4 * 1024 * 1024
}
fn default_execs() -> u8 {
    3
}
fn default_timeout_secs() -> u32 {
    120
}

/// What staff ask for: the task minus the org, which the route derives from
/// the workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IsolationProbeRequest {
    pub workspace_id: Uuid,
    #[serde(default)]
    pub argv: Option<Vec<String>>,
    #[serde(default = "default_stdin_bytes")]
    pub stdin_bytes: u32,
    #[serde(default = "default_execs")]
    pub execs: u8,
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u32,
    #[serde(default)]
    pub min_level: MinLevel,
}

impl IsolationProbeRequest {
    pub fn into_task(self, org_id: Uuid) -> IsolationProbeTask {
        IsolationProbeTask {
            workspace_id: self.workspace_id,
            org_id,
            argv: self.argv,
            stdin_bytes: self.stdin_bytes,
            execs: self.execs,
            timeout_secs: self.timeout_secs,
            min_level: self.min_level,
        }
    }
}

/// The task's payload, as stored on the queue row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IsolationProbeTask {
    pub workspace_id: Uuid,
    pub org_id: Uuid,
    /// Run this instead of the built-in probe.
    #[serde(default)]
    pub argv: Option<Vec<String>>,
    /// Bytes of deterministic pseudo-random input each exec is fed.
    #[serde(default = "default_stdin_bytes")]
    pub stdin_bytes: u32,
    /// How many commands to run in the one environment.
    #[serde(default = "default_execs")]
    pub execs: u8,
    /// Each command's timeout.
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u32,
    #[serde(default)]
    pub min_level: MinLevel,
}

impl IsolationProbeTask {
    /// Whether the bounds hold, and if not, why.
    pub fn validate(&self) -> Result<(), String> {
        if self.stdin_bytes > MAX_STDIN_BYTES {
            return Err(format!("stdin_bytes is at most {MAX_STDIN_BYTES}"));
        }
        if !(1..=MAX_EXECS).contains(&self.execs) {
            return Err(format!("execs is between 1 and {MAX_EXECS}"));
        }
        if !(1..=MAX_TIMEOUT_SECS).contains(&self.timeout_secs) {
            return Err(format!("timeout_secs is between 1 and {MAX_TIMEOUT_SECS}"));
        }
        match &self.argv {
            Some(argv) => validate_argv(argv),
            None => Ok(()),
        }
    }
}

fn validate_argv(argv: &[String]) -> Result<(), String> {
    if argv.is_empty() || argv[0].is_empty() {
        return Err("argv names a program".to_string());
    }
    if argv.len() > MAX_ARGV {
        return Err(format!("argv has at most {MAX_ARGV} entries"));
    }
    if argv
        .iter()
        .any(|a| a.len() > MAX_ARG_BYTES || a.contains('\0'))
    {
        return Err(format!(
            "an argv entry is over {MAX_ARG_BYTES} bytes or holds a NUL"
        ));
    }
    Ok(())
}

/// The router's state: the run queue the task goes on and the flag reader.
#[derive(Clone)]
pub struct ProbeState {
    pub queue: Arc<dyn RunQueue<DatabaseTransaction>>,
    pub flags: &'static dyn FeatureFlags,
}

/// The routes, relative to `/admin/isolation-probe`.
pub fn router() -> Router<ProbeState> {
    Router::new()
        .route("/", post(start))
        .route("/{run_id}", get(read))
}

pub async fn start(
    State(state): State<ProbeState>,
    scope: AdminScope,
    body: Result<Json<IsolationProbeRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), Response> {
    let Json(request) =
        body.map_err(|e| error_body(StatusCode::BAD_REQUEST, "bad_request", Some(e.body_text())))?;
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    let org = org_of_workspace(&db, request.workspace_id, &scope).await?;
    if !state.flags.enabled(ISOLATION_PROBE, FlagScope::Org(org)) {
        return Err(error_body(
            StatusCode::CONFLICT,
            "flag_off",
            Some("isolation_probe is off for this org".into()),
        ));
    }
    let task = request.into_task(org);
    task.validate()
        .map_err(|reason| error_body(StatusCode::BAD_REQUEST, "invalid_probe", Some(reason)))?;
    let run_id = enqueue(&db, state.queue.as_ref(), &task)
        .await
        .map_err(db_err)?;
    tracing::info!(%run_id, workspace_id = %task.workspace_id, "isolation probe queued");
    Ok((StatusCode::ACCEPTED, Json(json!({ "run_id": run_id }))))
}

pub async fn read(scope: AdminScope, Path(run_id): Path<String>) -> Result<Json<Value>, Response> {
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    let run = agentic_runtime::entity::run::Entity::find_by_id(run_id)
        .one(&db)
        .await
        .map_err(db_err)?
        .filter(|r| r.source_type.as_deref() == Some(ISOLATION_PROBE_KIND))
        .ok_or_else(not_found)?;
    org_of_workspace(&db, run.workspace_id, &scope).await?;
    Ok(Json(json!({
        "status": run.task_status,
        "answer": run.answer,
        "metadata": run.metadata,
        // The executor's report (the timings): the coordinator keeps a task's
        // outcome metadata in `task_metadata`, not `metadata`.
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
    queue: &dyn RunQueue<DatabaseTransaction>,
    task: &IsolationProbeTask,
) -> Result<String, DbErr> {
    let run_id = Uuid::new_v4().to_string();
    let run = NewRootRun {
        run_id: run_id.clone(),
        workspace_id: task.workspace_id,
        name: RUN_NAME.to_string(),
        source_type: ISOLATION_PROBE_KIND.to_string(),
        metadata: Some(json!({ "trigger": "staff", "min_level": task.min_level.as_str() })),
        spec: TaskSpec::Custom {
            kind: ISOLATION_PROBE_KIND.to_string(),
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
#[path = "isolation_probe_tests.rs"]
pub(crate) mod tests;
