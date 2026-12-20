//! Where an Airway run executes, decided **before** the run starts.
//!
//! The executor calls [`prepare`] once it holds the pipeline's single-flight
//! lease and has built everything else, and before `AirwayWorker::execute`
//! sends the run's first event. With `airway_sandbox` on for the org, this is
//! where the environment is acquired, so a run that finds none can go back on
//! the queue ([`Prepared::Wait`]) instead of failing: nothing has started, and
//! the executor releases the lease on the way out. The agent's isolated runs
//! wait the same way (`isolation_agent`); the scaling plan is
//! `internal-docs/isolation-port.md`, "Scaling".
//!
//! What it acquires goes to the worker as [`Placed::Isolated`]
//! (`AirwayWorker::with_placement`), which runs in it and releases it. A
//! `Placed` that is dropped unused (the executor failed after preparing)
//! drops its environment, which releases it best effort (the port's rule 4),
//! and the backend's TTL is the backstop.

use std::time::Duration;

use oxy_isolation::IsolatedEnv;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use super::isolated::{
    self, IsolatedRun, IsolatedRuns, Placement, QUICKBOOKS_REFUSED, acquire_request, claim_failure,
};

/// How long a run that found no environment is withheld before it is
/// claimed again.
pub const NO_ENV_RETRY: Duration = Duration::from_secs(30);
/// How long a run may wait for an environment, across retries, before the
/// queue dead-letters it (which fails the run). Longer than the agent's 10
/// minutes: a sync's data waits no worse for half an hour, and a burst of
/// scheduled syncs is exactly what fills the pools.
pub const NO_ENV_MAX_WAIT: Duration = Duration::from_secs(30 * 60);

/// Where a run goes, decided: what the worker is handed.
pub enum Placed {
    /// This process, as before the flag.
    InProcess,
    /// An environment already acquired for this run, owned by `org`'s
    /// workspace.
    Isolated {
        env: Box<dyn IsolatedEnv>,
        org: Uuid,
    },
    /// Nowhere: the run fails with this error, through the worker, so its
    /// stream says why and its lease is released as on any other failure.
    Refused(String),
}

/// What [`prepare`] found.
pub enum Prepared {
    /// Start the run, placed so.
    Ready(Placed),
    /// No environment yet, and nothing started: put the run back on the queue
    /// ([`NO_ENV_RETRY`], up to [`NO_ENV_MAX_WAIT`]). The reason is for logs.
    Wait(String),
}

/// Which run is being placed.
pub struct RunToPlace<'a> {
    pub run_id: &'a str,
    pub workspace_id: Uuid,
    pub source_kind: &'a str,
}

/// Decide where `run` executes and, isolated, acquire its environment.
/// `runs` is the process's installed port and gate (`isolated::installed`);
/// `None` places every run in process.
pub async fn prepare(
    runs: Option<&IsolatedRuns>,
    db: &DatabaseConnection,
    run: RunToPlace<'_>,
) -> Prepared {
    let (isolation, org) = match isolated::placement(runs, db, run.workspace_id).await {
        Placement::InProcess => return Prepared::Ready(Placed::InProcess),
        Placement::Unknown(why) => return Prepared::Ready(Placed::Refused(why)),
        Placement::Isolated { isolation, org } => (isolation, org),
    };
    if run.source_kind == "quickbooks" {
        return Prepared::Ready(Placed::Refused(QUICKBOOKS_REFUSED.to_string()));
    }
    let request = acquire_request(&IsolatedRun {
        run_id: run.run_id,
        org,
        workspace_id: run.workspace_id,
        source_kind: run.source_kind,
    });
    match acquire_detached(isolation, request).await {
        Ok(env) => Prepared::Ready(Placed::Isolated { env, org }),
        Err(e) if e.retryable() => {
            tracing::info!(run_id = %run.run_id, error = %e,
                "airway: no isolated environment yet, the run waits on the queue");
            Prepared::Wait(format!("no isolated environment yet: {e}"))
        }
        Err(e) => Prepared::Ready(Placed::Refused(claim_failure(&e))),
    }
}

/// [`isolated::acquire`] in a task of its own, awaited. The executor runs
/// [`prepare`] inside the claim's start, which the worker drops on a Stop, a
/// peer cancel or a lost claim. Dropped halfway, a backend's acquire would
/// leave its claim behind (on Kubernetes, created and not yet bound: no
/// environment exists for a drop to release), holding a sandbox and a slot of
/// the org's cap until its TTL. Detached, the acquire finishes either way,
/// and an environment nobody awaits any more is dropped, which releases it.
async fn acquire_detached(
    isolation: std::sync::Arc<dyn oxy_isolation::Isolation>,
    request: oxy_isolation::AcquireRequest,
) -> Result<Box<dyn IsolatedEnv>, oxy_isolation::IsolationError> {
    let task = agentic_core::hub_task::spawn_with_hub(async move {
        isolated::acquire(isolation.as_ref(), &request).await
    });
    task.await.unwrap_or_else(|e| {
        Err(oxy_isolation::IsolationError::Backend(format!(
            "the acquire task ended without an answer: {e}"
        )))
    })
}

// Tested beside the worker path, with its fakes: `isolated_worker_tests.rs`.
