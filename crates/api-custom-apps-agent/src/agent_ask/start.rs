//! The two ways an ask's run starts: queued for any driver on the fleet, or —
//! on an app's staging host — driven in the request's own process.
//!
//! **A live ask is queued** ([`queue_ask`]). The request checks the agent can
//! start, writes the run, its extension row and its `queued` Global entry in
//! one transaction, and returns. Whichever driver claims the entry runs
//! [`super::executor::AgentAskExecutor`], which builds the caller's context
//! from the record written here and starts the pipeline
//! [`super::pipeline::ask_pipeline`] defines for both paths. The replica that
//! took the request can go away without the ask going with it: a driver that
//! dies mid-run leaves an ask the next claim resumes from its checkpoint or
//! closes as interrupted, never one that starts again from the top.
//!
//! **A staging ask is driven here** ([`drive_here`]). Its platform holds every
//! write inside the request's process (`oxy_workspace_runtime::write_hold`), and recovery
//! retires a run carrying the preview stamp at its stamp check, before any
//! executor. Moving it would mean rebuilding the hold on the driver.
//!
//! Both go through the analytics driver port (`agentic_runtime::drivers::
//! AnalyticsRuns`, depth agentic-4 B3): the queue's check and seed, and the
//! staging start, awaited in the request's future (so a dropped request drops
//! the start, and its guard fails the run), then driven on a spawn as before.
//!
//! What a bundle sees differ between the two only where the queued one is
//! better or later: its first event about one latency-worker poll (1 s) later;
//! a failure after the run exists (no model, a bad connector) as a terminal
//! `error` on the stream instead of a `500` on the start; and an `error`
//! saying "interrupted — ask again" where a dead handler-driven drive used to
//! leave the stream open for ever.

use std::sync::Arc;

use agentic_runtime::drivers::{AnalyticsRuns, DriveArgs};
use agentic_runtime::errors::PipelineError;
use agentic_runtime::platform::PlatformContext;
use agentic_runtime::queued_run::QueuedAnalyticsRun;
use axum::http::StatusCode;
use axum::response::Response;
use sentry::SentryFutureExt;
use tokio::sync::{mpsc, watch};
use tracing::{error, warn};
use uuid::Uuid;

use super::{AskRequest, boxed, caller, err, err_with_hint, pipeline, task};
use oxy_custom_apps::gate::CustomAppContext;
use oxy_workspace_runtime::write_hold::{HoldScope, scope_if};

/// Queue a live ask: check its agent can start, then seed the run and its
/// entry, through `analytics`. Returns the run id. Registers nothing in this
/// process — see `agentic_pipeline::queued_run` for why the submitter must not.
pub(super) async fn queue_ask(
    analytics: &dyn AnalyticsRuns,
    platform: &Arc<dyn PlatformContext>,
    gates_ctx: &CustomAppContext,
    req: &AskRequest,
    thread_id: Uuid,
    agent_id: &str,
) -> Result<String, Response> {
    if let Err(e) = analytics.check_agent(platform, agent_id).await {
        warn!(%agent_id, error = %e, "custom-app ask: the agent cannot start");
        return Err(start_failed(agent_id, &e));
    }
    let run = QueuedAnalyticsRun {
        run_id: Uuid::new_v4().to_string(),
        workspace_id: gates_ctx.workspace.id,
        agent_id: agent_id.to_string(),
        question: req.question.clone(),
        thread_id: Some(thread_id),
        thinking_mode: Default::default(),
        metadata: [(
            caller::RUN_CALLER_KEY.to_string(),
            caller::RunCaller::of(&gates_ctx.gated()).to_metadata(),
        )]
        .into_iter()
        .collect(),
        spec: task::spec(),
    };
    if let Err(e) = analytics.seed_queued(&run).await {
        error!(error = %e, "custom-app ask: could not queue the run");
        return Err(err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not start the ask",
        ));
    }
    Ok(run.run_id)
}

/// What a staging ask is driven with in this process: the process's
/// `AgenticState`, where its answer and cancel channels are registered, and
/// the analytics driver port it is started and driven on. The port's drive
/// runs on the database, runtime state and task router `oxy-server` built
/// that same `AgenticState` with (`agentic_surface::drivers_for`).
pub(super) struct HereDrive<'a> {
    pub(super) state: &'a Arc<agentic_runtime::agentic_state::AgenticState>,
    pub(super) analytics: &'a dyn AnalyticsRuns,
}

/// Drive a staging ask in this process, inside its hold, as every ask was
/// driven before asks were queued. Returns the run id.
pub(super) async fn drive_here(
    here: HereDrive<'_>,
    platform: Arc<dyn PlatformContext>,
    gates_ctx: &CustomAppContext,
    req: &AskRequest,
    thread_id: Uuid,
    agent_id: &str,
    hold: HoldScope,
) -> Result<String, Response> {
    // The caller is recorded on the run in the insert that creates it:
    // whatever drives this run later without this request rebuilds the
    // context from that record instead of running it on its own subject-less
    // platform — see `caller`.
    let mut start = pipeline::ask_pipeline(
        platform.clone(),
        gates_ctx.workspace.id,
        &req.question,
        Some(thread_id),
        agent_id,
    );
    start.run_metadata.insert(
        caller::RUN_CALLER_KEY.to_string(),
        caller::RunCaller::of(&gates_ctx.gated()).to_metadata(),
    );

    // Inside the hold, so the run row is stamped. Awaited in this request's
    // future: the port spawns nothing before it returns.
    let started = match boxed(|| scope_if(Some(hold), here.analytics.start(start))).await {
        Ok(s) => s,
        Err(e) => {
            warn!(%agent_id, error = %e, "custom-app ask: pipeline start failed");
            return Err(start_failed(agent_id, &e.source));
        }
    };
    let run_id = started.run_id().to_string();

    // `cancel_tx` is the live wire — `cancel::cancel_ask` signals through this
    // watch channel (`RuntimeState::cancel`) to abort the coordinator's drive
    // loop on the same instance. A cancel that lands on ANOTHER replica reaches
    // it within about 5 s through the durable flag, which the drive's
    // driver-lease ticker polls (`agentic_runtime::lifecycle::driver_lease`).
    //
    // `answer_tx` is registered but the custom-app surface exposes no
    // `/answer` endpoint — clarification answers go through `useAgentRun`'s
    // re-`ask()` (new run, same thread_id). The drive path still takes the
    // receiver, so the channel must exist.
    let (answer_tx, answer_rx) = mpsc::channel::<String>(1);
    let (cancel_tx, cancel_rx) = watch::channel(false);
    here.state.register(&run_id, answer_tx, cancel_tx);

    // `agentic_pipeline::drive_with_coordinator`, on the drivers' own
    // database, runtime state and task router.
    let drive = started.drive(DriveArgs {
        answer_rx,
        cancel_rx,
        platform,
    });
    let run_id_for_drive = run_id.clone();
    // Built in `boxed`'s frame too: the drive's future is a large one.
    tokio::spawn(boxed(|| {
        async move {
            drive.await;
            tracing::debug!(run_id = %run_id_for_drive, "custom-app ask: drive finished");
        }
        // The drive outlives the 202 this handler returns, so the request's hub
        // is gone by the time the pipeline runs. It carries the bundle's prompt
        // and the warehouse errors answering it, and nothing under
        // `agentic_pipeline` has a `custom_apps` target for barrier 1 to read,
        // so the tag has to travel with it (`middlewares::sentry_surface`).
        .bind_hub(sentry::Hub::current())
    }));
    Ok(run_id)
}

/// The response to a start that could not begin: `agent_not_found` (`404`)
/// with a hint where to look, `503` for a start that succeeds later (not
/// compiled yet), `500` otherwise. The same answer whichever path started.
fn start_failed(agent_id: &str, e: &PipelineError) -> Response {
    let msg = e.to_string();
    // Retryable first: a failed read's text may well say "not found" (a
    // backend error, a missing relation), and it is still not a missing agent.
    if e.is_retryable() {
        return err(StatusCode::SERVICE_UNAVAILABLE, msg);
    }
    if msg.contains("not found") || msg.contains("No such file") {
        return err_with_hint(
            StatusCode::NOT_FOUND,
            msg,
            "agent_not_found",
            format!(
                "No compiled agent matches `{agent_id}`. An agent is found by its \
                 path (such as `agents/sales.agentic.yml`, with or without the \
                 extension), by its `name:`, or by its file stem when only one \
                 agent has it. Classic `.agent.yml` agents are retired; \
                 `oxy migrate-agents` converts them."
            ),
        );
    }
    err(StatusCode::INTERNAL_SERVER_ERROR, msg)
}
