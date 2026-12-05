//! Airway run lifecycle handlers.
//!
//! Airway is queue-driven like automation: `POST /runs` seeds an
//! `agentic_runs` row + `airway_run_extensions` row and enqueues a
//! **`Global`** `TaskSpec::Airway`, which a driver process — normally a
//! worker-fleet pod, not this one — claims and drives to completion. The
//! handler itself does no driving; see `start_and_drive`.
//!
//! SSE just streams whatever lands in `agentic_run_events` — the registry
//! routes by `source_type = "airway"`, so the shared `stream_events` handler
//! needs no airway awareness. It does need a timer rather than the in-process
//! notifier, though, now that the writer is usually another pod: see
//! `REMOTE_DRIVER_POLL_INTERVAL` in `agentic_runtime::lifecycle::run_stream`.
//!
//! ## Routes
//!
//! | Method | Path                              | Purpose |
//! |--------|-----------------------------------|---------|
//! | POST   | `/agentic-airway/runs`            | Start a run |
//! | GET    | `/agentic-airway/runs/:id/events` | SSE stream (shared handler) |
//! | POST   | `/agentic-airway/runs/:id/cancel` | Cancel a running pipeline |
//!
//! ## Every drive is queued
//!
//! Everything routed through [`start_and_drive`] (`/runs` and the
//! single-window `/backfill`) enqueues `TaskScope::Global` and drives nothing
//! locally. The chunked backfill (`/chunked-backfill`) and its resume
//! (`/resume-backfill`) record or read the range and enqueue an
//! `airway_backfill_range` task (`agentic_pipeline::backfill_task`) the same
//! way; a worker drives the chunks. They used to drive in a detached task in
//! the accepting process, which pinned them to the Factory.
//!
//! ## Which pod serves which route follows from that
//!
//! `crate::airway_router_roles` declares it per route. Every route here only
//! reads and writes Postgres and resolves its pipeline through the compile
//! boundary, so every route is `FleetOk`: any replica answers it, and a
//! pipeline can be started, backfilled, stopped and reset while the Factory
//! (`OXY_ROLE=ide`) is down. On a replica a ref the boundary cannot supply
//! answers a retryable `503` (`airway_not_servable`), never a `400`.

use std::sync::Arc;

use axum::{
    Json,
    extract::{Extension, Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde::Serialize;
use tokio::sync::{mpsc, watch};

use agentic_runtime::airway::AirwayRunError;
use agentic_runtime::airway::backfill::{
    BackfillRangeTask, ChunkGranularity, enqueue_backfill_range, enumerate_chunks,
};
use agentic_runtime::airway::reset::{CursorRefusal, CursorScope, ResetCursorsError};
use agentic_runtime::airway_request::StartAirwayRequest;
use agentic_runtime::drivers::{AgenticDrivers, CreateBackfillRange};
use agentic_runtime::platform::PlatformContext;
use agentic_runtime::run_metadata::stamp_started_by;
use oxy_authn::extractor::AuthenticatedUserExtractor;
use uuid::Uuid;

use super::airway_not_servable::{
    NotServable, reset_cursors_error_response, reset_schema_error_response,
};
use super::run_scope::ensure_run_access;
use crate::state::{AgenticRoutes, AgenticState};

#[derive(Serialize)]
pub struct CreateAirwayRunResponse {
    pub run_id: String,
}

#[derive(Deserialize)]
pub struct AirwayRunIdPath {
    id: String,
}

#[derive(Deserialize)]
pub struct ListRunsQuery {
    pub pipeline_ref: String,
    /// Hard cap to keep responses bounded; the dropdown only shows the
    /// most-recent N. Defaults to 50, clamped to 200.
    #[serde(default)]
    pub limit: Option<u64>,
}

// ── GET /agentic-airway/runs?pipeline_ref=... ──────────────────────────────

/// Workspace-scoped: `pipeline_ref` is a workspace-relative path, so it is
/// only unique together with the workspace. `platform.workspace_id()` is the
/// id `start_and_drive` stamps on the run, so the filter matches it in every
/// serve mode (the nil UUID in local mode included).
pub async fn list_runs_for_pipeline(
    State(AgenticRoutes { drivers, .. }): State<AgenticRoutes>,
    Extension(platform): Extension<Arc<dyn PlatformContext>>,
    axum::extract::Query(q): axum::extract::Query<ListRunsQuery>,
) -> Response {
    let limit = q.limit.unwrap_or(50).min(200);
    match drivers
        .airway
        .list_runs(platform.workspace_id(), &q.pipeline_ref, limit)
        .await
    {
        Ok(runs) => Json(runs).into_response(),
        Err(e) => {
            tracing::error!(%e, "list_runs_for_pipeline failed");
            (StatusCode::INTERNAL_SERVER_ERROR, format!("list runs: {e}")).into_response()
        }
    }
}

// ── POST /agentic-airway/runs ──────────────────────────────────────────────

pub async fn create_airway_run(
    State(AgenticRoutes { state, drivers }): State<AgenticRoutes>,
    Extension(platform): Extension<Arc<dyn PlatformContext>>,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    Json(body): Json<StartAirwayRequest>,
) -> Response {
    // Write-side authz: a caller-supplied `thread_id` is persisted on
    // the run and surfaces in that thread's feed. Without this check
    // any authed user could attach a run to someone else's thread
    // (read-side is already guarded by `ensure_run_access`).
    if let Some(tid) = body.thread_id {
        match state.thread_owner.thread_owner(tid).await {
            Ok(None) => return (StatusCode::NOT_FOUND, "thread not found").into_response(),
            Ok(Some(Some(owner_id))) if owner_id != user.id => {
                return (StatusCode::FORBIDDEN, "access denied").into_response();
            }
            Ok(_) => {}
            Err(e) => {
                return (StatusCode::INTERNAL_SERVER_ERROR, format!("db error: {e}"))
                    .into_response();
            }
        }
    }

    start_and_drive(&state, &drivers, platform, body, user.id).await
}

/// Shared tail for the airway start handlers: seed the run, map
/// `start_airway_run` errors to status codes, then register the cancel/answer
/// channels and return. The queued `TaskSpec::Airway` is claimed and driven by
/// a *driver process* — not by this handler. Both `create_airway_run` and
/// `backfill_airway` build their `StartAirwayRequest` and delegate here.
///
/// **The run is enqueued `Global`, and that is the whole point of this
/// function's shape.** It used to be `Scoped` plus an out-of-band
/// `spawn_airway_run_drive` on this very node, which meant a memory-heavy
/// pipeline executed inside whichever pod served the submit — and airway
/// submit routes were `IdeOnly` then, so that was always the IDE singleton, the
/// pod least able to afford it. `Global` hands the run to the durable queue,
/// where the worker fleet claims it (`internal-docs/worker-fleet.md`). It also
/// makes the run crash-recoverable for free: a dead claim is requeued by the
/// reaper and resumed by another worker, where the old direct-drive stranded it
/// at `running` forever.
///
/// It is also what lets these two routes be `FleetOk`: nothing below runs the
/// pipeline, holds a file open, or outlives the request, so a `serve` replica
/// with no working copy and no workers can accept the submit. Put a
/// direct-drive back here and that stops being true.
///
/// This ordering is load-bearing and was gotten wrong once. Going `Global`
/// before `oxy worker` could drive runs is what had to be reverted in
/// `54355b198` — nothing claimed the task and every run hung. It is safe now
/// only because the worker actually drives (Phase 1, #3014).
///
/// `oxy airway run` was the one direct-drive left: a one-shot with no fleet
/// behind it, whose own spawn was its worker. It was deleted on 2026-11-21;
/// `oxyc airway run` is a client of this route, so every run is queued.
async fn start_and_drive(
    state: &AgenticState,
    drivers: &AgenticDrivers,
    platform: Arc<dyn PlatformContext>,
    request: StartAirwayRequest,
    started_by: uuid::Uuid,
) -> Response {
    // `start_airway_run` only needs the workspace surface of the handle (its
    // three workspace pieces). `workspace_id` routes the row back to its
    // workspace, which is what lets an out-of-process driver rebuild the right
    // `PlatformContext` for the run; with the direct-drive gone it is the only
    // thing that does.
    let workspace_id = platform.workspace_id();
    // `AirwayRuns::submit` is `submit_airway_run`: `start_airway_run` at
    // `TaskScope::Global`, plus the one thing only an interactive submit does:
    // ask for a compile when the promoted revision does not serve the ref. Its
    // error is the port's, unchanged, so each maps to the status it did.
    let run_id = match drivers.airway.submit(platform, request, workspace_id).await {
        Ok(id) => id,
        Err(AirwayRunError::InvalidInput(msg)) | Err(AirwayRunError::Io(msg)) => {
            return (StatusCode::BAD_REQUEST, msg).into_response();
        }
        // 503 + Retry-After, not 400: the caller's ref may be perfectly good
        // and this node simply could not resolve it — a compile-boundary blip,
        // or a ref not in the promoted revision on a replica with no working
        // copy. Answering 400 tells a client to fix a request that is not
        // broken, and tells a retrying scheduler to stop.
        Err(AirwayRunError::Unavailable(msg)) => {
            return NotServable::Unavailable(msg).into_response();
        }
        Err(AirwayRunError::NotInRevision(msg)) => {
            return NotServable::NeedsRecompile(msg).into_response();
        }
        Err(AirwayRunError::Airway(e)) => {
            // Spec parse / validation failure — caller's input problem.
            return (StatusCode::BAD_REQUEST, format!("airway spec: {e}")).into_response();
        }
        // 409, not 500: nothing is broken — this pipeline is already running.
        // The active run id rides the body so the UI can link to it rather
        // than telling the user to go hunt for it.
        Err(AirwayRunError::AlreadyRunning {
            pipeline_name,
            run_id,
        }) => {
            return (
                StatusCode::CONFLICT,
                Json(serde_json::json!({
                    "error": "pipeline_already_running",
                    "pipeline_name": pipeline_name,
                    "run_id": run_id,
                })),
            )
                .into_response();
        }
        Err(e) => {
            tracing::error!(%e, "airway run start failed");
            return (StatusCode::INTERNAL_SERVER_ERROR, format!("start: {e}")).into_response();
        }
    };

    // Who to tell if it fails; best-effort, as for an automation.
    if let Err(e) = stamp_started_by(&state.db, &run_id, started_by).await {
        tracing::warn!(%e, run_id = %run_id, "airway run: could not record who started it");
    }

    // Register cancel + answer channels so the Stop button works. Airway never
    // consumes answers (no HITL), but `register` wants the pair; the answer_rx
    // is simply dropped.
    //
    // The `cancel_rx` is dropped too, and that is not a leak of intent: the
    // driver is in another process, so an in-memory watch channel cannot reach
    // it. `cancel_airway_run` writes the durable cancel flag
    // (`crud::request_cancel`) which the out-of-process driver polls; the
    // in-memory `cancel_tx` stays registered only so `state.cancel(..)` can
    // still answer "was this run live here?" on the node that accepted it.
    //
    // Registering the notifier also keeps this node's SSE stream on its fast
    // path when the driver happens to be local (`OXY_ROLE=all`). When it is
    // NOT local, nothing in this process ever rings that notifier — see
    // `stream_events`, which is why it polls on a timer rather than parking on
    // the notifier alone.
    //
    // None of this is load-bearing across pods, which is what lets the route
    // be `FleetOk`: the registration lives in THIS process only, and the
    // stream or cancel that follows may land on any other replica. Both work
    // there with nothing registered — `stream_events` polls the event table,
    // and `cancel_airway_run` writes the durable flag and reads the queue row.
    let (answer_tx, _answer_rx) = mpsc::channel::<String>(1);
    let (cancel_tx, _cancel_rx) = watch::channel(false);
    state.register(&run_id, answer_tx, cancel_tx);

    Json(CreateAirwayRunResponse { run_id }).into_response()
}

// ── POST /agentic-airway/backfill ──────────────────────────────────────────

#[derive(Deserialize)]
pub struct BackfillAirwayRequest {
    /// Path to a `.airway.yml`, relative to the workspace root.
    pub pipeline_ref: String,
    /// Inclusive lower bound (RFC3339). The window is half-open `[from, to)`.
    pub from: chrono::DateTime<chrono::Utc>,
    /// Exclusive upper bound (RFC3339).
    pub to: chrono::DateTime<chrono::Utc>,
    /// Optional subset of resources to backfill. Empty = whole spec; the
    /// non-date-windowed resources just ignore the window.
    #[serde(default)]
    pub resources: Vec<String>,
}

/// Start a bounded date-window backfill. Pins `[from, to)` onto the
/// date-windowed source (toast, quickbooks, sp_api) and drives a normal run; a
/// live pipeline's incremental state is unaffected either way — quickbooks
/// freezes its cursor, toast and sp_api advance one in a run-scoped store so
/// the backfill can resume. Other source kinds are rejected by the executor.
pub async fn backfill_airway(
    State(AgenticRoutes { state, drivers }): State<AgenticRoutes>,
    Extension(platform): Extension<Arc<dyn PlatformContext>>,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    Json(body): Json<BackfillAirwayRequest>,
) -> Response {
    if body.from >= body.to {
        return (
            StatusCode::BAD_REQUEST,
            "backfill `from` must be strictly before `to`",
        )
            .into_response();
    }

    let request = StartAirwayRequest {
        pipeline_ref: body.pipeline_ref,
        variables: None,
        thread_id: None,
        resources: body.resources,
        schedule_id: None,
        trigger: Some("backfill".to_string()),
        logical_date: None,
        retry_of: None,
        backfill_from: Some(body.from.to_rfc3339()),
        backfill_to: Some(body.to.to_rfc3339()),
    };

    start_and_drive(&state, &drivers, platform, request, user.id).await
}

// ── POST /agentic-airway/chunked-backfill ──────────────────────────────────

#[derive(Deserialize)]
pub struct ChunkedBackfillRequest {
    /// Path to a `.airway.yml`, relative to the workspace root.
    pub pipeline_ref: String,
    /// Inclusive lower bound (RFC3339). The window is half-open `[from, to)`.
    pub from: chrono::DateTime<chrono::Utc>,
    /// Exclusive upper bound (RFC3339).
    pub to: chrono::DateTime<chrono::Utc>,
    /// Chunk size: `month` | `week` | `day`.
    pub granularity: String,
    /// Resources to replay. Empty (or omitted) means every resource the
    /// pipeline declares.
    ///
    /// Worth setting on any source with SNAPSHOT resources. A backfill run is
    /// run-scoped, so a snapshot sees empty state, concludes it has never run,
    /// and pulls its ordinary daily snapshot on EVERY chunk — for a period the
    /// upstream serves no historical form of. On a 13-chunk sp_api backfill
    /// that is ~39 report jobs spent against a daily quota shared with the
    /// vendor's own UI, which then refuses the windowed reports that were the
    /// point. The scope is stored on the range, so `/resume-backfill` keeps it.
    #[serde(default)]
    pub resources: Vec<String>,
    /// Accepted for compatibility and IGNORED: chunks of one pipeline run one
    /// at a time. They share a single `<schema>_raw.<table>` staging buffer whose fold
    /// watermark spans the whole buffer, so a parallel chunk's fold drains
    /// another's partially-loaded rows. Defaults to 1; the driver clamps
    /// regardless, and a higher value only logs a warning.
    #[serde(default)]
    pub concurrency: Option<usize>,
}

#[derive(Serialize)]
pub struct ChunkedBackfillResponse {
    /// The backfill range created for this window. Poll
    /// `/coverage?range_id=…`, or list via `/backfill-ranges`, for progress.
    pub range_id: Uuid,
    /// Number of chunks the window was split into (also the number of
    /// checkpoint rows the driver will drive).
    pub chunk_count: usize,
}

/// Start a chunked backfill: create a `backfill_ranges` row for `[from, to)`,
/// split it into `granularity` chunks, and drive each as a bounded window,
/// checkpointing each outcome under the range.
///
/// Returns immediately with the range id + chunk count — the actual drive runs
/// detached (it can take far longer than a request). Each POST creates a NEW
/// range (a distinct entry in the ranges gantt); to resume a range's failed or
/// interrupted chunks — including recovering a mid-drive process restart — POST
/// `/resume-backfill { range_id }`, which re-drives only the range's not-`done`
/// chunks. Progress is read via `GET /coverage?range_id`.
///
/// `FleetOk`: the range is recorded here and driven by the worker fleet from a
/// queued task, so nothing outlives this request in this process.
pub async fn chunked_backfill(
    State(AgenticRoutes { state, drivers }): State<AgenticRoutes>,
    Extension(platform): Extension<Arc<dyn PlatformContext>>,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    Json(body): Json<ChunkedBackfillRequest>,
) -> Response {
    if body.from >= body.to {
        return (
            StatusCode::BAD_REQUEST,
            "backfill `from` must be strictly before `to`",
        )
            .into_response();
    }
    let granularity = match ChunkGranularity::parse(&body.granularity) {
        Some(g) => g,
        None => {
            return (
                StatusCode::BAD_REQUEST,
                format!(
                    "invalid granularity `{}` (expected month|week|day)",
                    body.granularity
                ),
            )
                .into_response();
        }
    };
    let workspace_id = platform.workspace_id();
    // 1, not 4: chunks of one pipeline are serialized (they share a single
    // `<schema>_raw.<table>` staging buffer whose fold watermark spans the whole buffer).
    // The driver clamps regardless, so a persisted 4 only bought an
    // ignored-value warning on every drive of every HTTP-created range.
    let concurrency = body.concurrency.unwrap_or(1).clamp(1, 16);
    // No merge: this range owns exactly the chunks its window enumerates.
    let chunk_count = enumerate_chunks(body.from, body.to, granularity).len();

    // Record the range up front (captures the initiating user), then queue its
    // drive — the chunks run well beyond a request's lifetime. Checkpoints make
    // a re-drive (a reclaimed task, or a Resume) continue from the not-`done`
    // chunks. Variables are None — the HTTP path renders the spec from
    // persisted config, like the single-window backfill.
    let range = CreateBackfillRange {
        workspace_id,
        pipeline_ref: body.pipeline_ref.clone(),
        from: body.from,
        to: body.to,
        granularity,
        concurrency: concurrency as i32,
        created_by: Some(user.id),
        resources: body.resources.clone(),
    };
    let range_id = match drivers.airway.create_backfill_range(range).await {
        Ok(id) => id,
        Err(e) => {
            tracing::error!(%e, "chunked backfill: create range failed");
            return (StatusCode::INTERNAL_SERVER_ERROR, format!("backfill: {e}")).into_response();
        }
    };

    // The worker fleet drives it: a queued task, so the drive survives this
    // pod and runs where workers do (`agentic_pipeline::backfill_task` runs
    // what `agentic_runtime::airway::backfill::enqueue_backfill_range` queues).
    let task = BackfillRangeTask {
        range_id,
        resume: false,
    };
    if let Err(e) = enqueue_backfill_range(&state.db, &*state.run_queue, workspace_id, task).await {
        tracing::error!(%e, pipeline_ref = %body.pipeline_ref, %range_id, "chunked backfill: enqueue failed");
        return (StatusCode::INTERNAL_SERVER_ERROR, format!("backfill: {e}")).into_response();
    }

    Json(ChunkedBackfillResponse {
        range_id,
        chunk_count,
    })
    .into_response()
}

// ── POST /agentic-airway/resume-backfill ───────────────────────────────────

#[derive(Deserialize)]
pub struct ResumeBackfillRequest {
    /// The backfill range to resume.
    pub range_id: Uuid,
}

/// Resume a backfill range: re-run exactly its not-`done` chunks (read straight
/// from the range's checkpoints, at the range's stored concurrency). Returns the
/// count it will re-run; the drive is queued like `chunked_backfill`, and
/// progress is read via `GET /coverage?range_id=…`. `FleetOk` for the same
/// reason.
pub async fn airway_resume(
    State(AgenticRoutes { state, drivers }): State<AgenticRoutes>,
    Extension(platform): Extension<Arc<dyn PlatformContext>>,
    AuthenticatedUserExtractor(_user): AuthenticatedUserExtractor,
    Json(body): Json<ResumeBackfillRequest>,
) -> Response {
    let range_id = body.range_id;
    // Count the missing chunks up front (for the response) — the same not-`done`
    // set the detached resume will drive. Workspace-scoped read.
    let missing = match drivers
        .airway
        .range_coverage(platform.workspace_id(), range_id)
        .await
    {
        Ok(report) => report.summary.missing,
        Err(e) => {
            tracing::error!(%e, "airway resume: coverage read failed");
            return (StatusCode::INTERNAL_SERVER_ERROR, format!("resume: {e}")).into_response();
        }
    };
    // Queued for the worker fleet, like `chunked_backfill`; the drive re-checks
    // the range's workspace (`resume_backfill_range`).
    let task = BackfillRangeTask {
        range_id,
        resume: true,
    };
    if let Err(e) =
        enqueue_backfill_range(&state.db, &*state.run_queue, platform.workspace_id(), task).await
    {
        tracing::error!(%e, %range_id, "airway resume: enqueue failed");
        return (StatusCode::INTERNAL_SERVER_ERROR, format!("resume: {e}")).into_response();
    }

    Json(ChunkedBackfillResponse {
        range_id,
        chunk_count: missing,
    })
    .into_response()
}

// ── GET /agentic-airway/backfill-ranges?pipeline_ref=... ───────────────────

#[derive(Deserialize)]
pub struct BackfillRangesQuery {
    pub pipeline_ref: String,
}

/// List a pipeline's backfill ranges (newest first) with each range's chunk
/// tally — the source for the ranges gantt. Read-only, workspace-scoped.
pub async fn airway_backfill_ranges(
    State(AgenticRoutes { drivers, .. }): State<AgenticRoutes>,
    Extension(platform): Extension<Arc<dyn PlatformContext>>,
    AuthenticatedUserExtractor(_user): AuthenticatedUserExtractor,
    axum::extract::Query(q): axum::extract::Query<BackfillRangesQuery>,
) -> Response {
    match drivers
        .airway
        .list_backfill_ranges(platform.workspace_id(), &q.pipeline_ref)
        .await
    {
        Ok(ranges) => Json(ranges).into_response(),
        Err(e) => {
            tracing::error!(%e, "airway backfill ranges failed");
            (StatusCode::INTERNAL_SERVER_ERROR, format!("ranges: {e}")).into_response()
        }
    }
}

// ── GET /agentic-airway/coverage?range_id=... ──────────────────────────────

#[derive(Deserialize)]
pub struct CoverageQuery {
    pub range_id: Uuid,
}

/// Coverage for a single backfill range: every checkpoint chunk plus a rollup
/// (done/total, loaded envelope, missing count). Read-only, workspace-scoped —
/// drives the UI's per-range coverage grid.
pub async fn airway_coverage(
    State(AgenticRoutes { drivers, .. }): State<AgenticRoutes>,
    Extension(platform): Extension<Arc<dyn PlatformContext>>,
    AuthenticatedUserExtractor(_user): AuthenticatedUserExtractor,
    axum::extract::Query(q): axum::extract::Query<CoverageQuery>,
) -> Response {
    match drivers
        .airway
        .range_coverage(platform.workspace_id(), q.range_id)
        .await
    {
        Ok(report) => Json(report).into_response(),
        Err(e) => {
            tracing::error!(%e, "airway coverage failed");
            (StatusCode::INTERNAL_SERVER_ERROR, format!("coverage: {e}")).into_response()
        }
    }
}

// ── POST /agentic-airway/runs/:id/cancel ───────────────────────────────────

pub async fn cancel_airway_run(
    Path(AirwayRunIdPath { id: run_id }): Path<AirwayRunIdPath>,
    State(AgenticRoutes { state, drivers }): State<AgenticRoutes>,
    Extension(platform): Extension<Arc<dyn PlatformContext>>,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
) -> Response {
    if let Err(resp) = ensure_run_access(&state, &user.id, &run_id, platform.workspace_id()).await {
        return resp;
    }
    // Durable cross-process cancel signal (see cancel_automation_run).
    agentic_runtime::crud::request_cancel(&state.db, &run_id)
        .await
        .ok();
    if !state.cancel(&run_id) {
        // No live cancel channel — which now means one of THREE things, and
        // only the first two want the defensive write below.
        //
        // (a) The run finished and its channels were deregistered. Handled by
        //     the `already_terminal` guard: must not rewrite a `done` run.
        // (b) No queue row at all — nothing will ever drive this. The only
        //     case the defensive write still reaches.
        //
        //     It used to say "a stuck queue row whose driver died", and that
        //     is now wrong: a dead driver's row reads `claimed` until the
        //     reaper requeues it, and `claimed` is in the live set below, so
        //     `driver_may_hold_it` is true and the write is skipped. That is
        //     the right outcome — the reaper owns dead claims and will requeue
        //     the row for someone to finish or fail properly — but the comment
        //     described the opposite, which in this file is worse than saying
        //     nothing.
        // (c) **The run is being driven in another process.** Since Phase 2 an
        //     interactive submit is enqueued `Global` and `start_and_drive`
        //     drops the `cancel_rx` — there is no local driver to receive on
        //     it — so `watch::Sender::send` fails for want of receivers and
        //     `state.cancel` reads `false` even though a worker is executing
        //     the pipeline right now. A scheduler-seeded run reaches the same
        //     place by never having been registered on this pod at all, which
        //     means (c) predates Phase 2 and is not only a new-code concern.
        //
        // Writing `failed` in (c) races a live driver: the user is shown
        // "cancelled by user" as a FAILURE while the pipeline keeps running,
        // and the driver's own terminal write lands afterwards on top of it.
        // Nothing is cancelled by that write — the durable `request_cancel`
        // above is what actually stops the run, and the driver turns it into a
        // proper `cancelled`.
        //
        // A live queue entry is what separates (c) from (b): `queued` or
        // `claimed` means a driver holds the row or is about to take it.
        // Errs toward NOT writing — a failed lookup is treated as "something
        // may be driving this", because the durable cancel flag has already
        // been written and is sufficient on its own, while a wrong defensive
        // write is not recoverable.
        let driver_may_hold_it =
            match agentic_runtime::crud::get_queue_entry(&state.db, &run_id).await {
                Ok(Some(entry)) => {
                    matches!(entry.queue_status.as_str(), "queued" | "claimed")
                }
                // No queue row at all, so nothing is going to drive it: the
                // defensive write is exactly right here.
                Ok(None) => false,
                // Unknown. Decline to write: the durable cancel flag is
                // already in, and it is what actually stops a live run, so
                // the cost is at most a slower cancel. A wrong `failed` on a
                // running pipeline is not recoverable.
                Err(e) => {
                    tracing::warn!(
                        %run_id, error = %e,
                        "airway cancel: queue lookup failed; skipping the \
                         defensive fail-write rather than risk racing a live \
                         driver"
                    );
                    true
                }
            };
        let already_terminal = match agentic_runtime::crud::get_run(&state.db, &run_id).await {
            Ok(Some(run)) => matches!(
                run.task_status.as_deref(),
                Some("done") | Some("failed") | Some("cancelled") | Some("timed_out")
            ),
            Ok(None) => true,
            Err(e) => {
                tracing::warn!(%run_id, error = %e, "airway cancel: status lookup failed");
                true
            }
        };
        if !already_terminal
            && !driver_may_hold_it
            && let Err(e) =
                agentic_runtime::crud::update_run_failed(&state.db, &run_id, "cancelled by user")
                    .await
        {
            tracing::warn!(%run_id, error = %e, "airway cancel: defensive DB update failed");
        }
        // Free the lease for a queued-but-unclaimed run, whose `drive` never
        // ran and so never releases. Gated on unclaimed deliberately: cancel is
        // polled, so on a replica that isn't driving, the worker may still be
        // mid-fold — releasing there would admit a second run alongside one
        // still writing. That case is left to the worker's own release.
        drivers.airway.release_if_unclaimed(&run_id).await;
        // Wake any local SSE subscriber to re-read immediately rather than
        // wait out its poll interval.
        state.notify(&run_id);
        // Clear the channel maps only when this handler has actually settled
        // the run. `deregister` drops all three `state.register` created
        // (`notifiers`, `answer_txs`, `cancel_txs`) — the drive that used to
        // do this is gone, and the remote driver's own `deregister` runs in
        // its process, not ours.
        //
        // Gated because a worker may still be driving: `stream_events` no
        // longer treats a missing notifier as "the run is over" (it asks the
        // run row), so dropping it early is not the hang it once was — but it
        // would still discard the `cancel_tx` for a live run and cost this pod
        // the ability to answer "was this run live here?". Left registered,
        // the stream delivers the driver's real `cancelled` when it lands and
        // reaps the maps itself.
        if !driver_may_hold_it {
            state.deregister(&run_id);
        }
    }
    StatusCode::NO_CONTENT.into_response()
}

// ── POST /agentic-airway/reset-schema ──────────────────────────────────────
//
// Drop a pipeline's destination tables and clear its stored
// `airway_pipeline_state` row (schema + incremental cursors) so a later run
// re-infers a fresh schema. Airhouse destinations only. Returns the dropped
// table names. Authed: this destroys ingested data, so it must not be open.

#[derive(Deserialize)]
pub struct ResetSchemaRequest {
    /// Path to a `.airway.yml`, relative to the workspace root.
    pub pipeline_ref: String,
}

#[derive(Serialize)]
pub struct ResetSchemaResponse {
    /// Tables dropped at the destination. Empty when the pipeline had never
    /// provisioned a schema (state is still cleared).
    pub dropped_tables: Vec<String>,
}

pub async fn reset_airway_schema(
    State(AgenticRoutes { drivers, .. }): State<AgenticRoutes>,
    Extension(platform): Extension<Arc<dyn PlatformContext>>,
    AuthenticatedUserExtractor(_user): AuthenticatedUserExtractor,
    Json(req): Json<ResetSchemaRequest>,
) -> Response {
    // Reset only needs the platform (workspace + secret resolution) and the
    // db: the port runs it on a `bare` executor, which single-sources the
    // builder/automation knobs as `None`.
    match drivers
        .airway
        .reset_schema(platform, &req.pipeline_ref)
        .await
    {
        Ok(dropped_tables) => Json(ResetSchemaResponse { dropped_tables }).into_response(),
        Err(e) => {
            let error = e.to_string();
            // Status, `Retry-After` and the error code from one mapping, shared
            // with the cursor routes and matching the start path's answer for
            // the same condition — see `airway_not_servable`.
            let response = reset_schema_error_response(e);
            tracing::warn!(
                %error,
                pipeline_ref = %req.pipeline_ref,
                status = response.status().as_u16(),
                "reset_airway_schema failed"
            );
            response
        }
    }
}

// ── GET /agentic-airway/resource-cursors?pipeline_ref=... ──────────────────
//
// The resource names `/reset-cursors` will accept for this pipeline. Read-only.
//
// Exists so a caller can *offer* the names rather than ask for them. The scope
// takes the raw keys of `PipelineState::resource_states`; the nearest thing a UI
// can otherwise reach is a table name from a run's lineage, which is that name
// put through `NamingConvention::SnakeCase`. Where the two diverge, a reset
// scoped to the table name clears nothing and reports the name under
// `not_held` — a silent no-op on the control that exists to be the safe
// alternative to dropping every table.
//
// `FleetOk`, with `/reset-cursors`: the picker and the reset it feeds have to be
// reachable from the same pods. It resolves a `pipeline_ref` through the
// compile boundary and reads one state row; on a replica a ref the boundary
// cannot supply answers a retryable 503 rather than reading a working copy.

#[derive(Deserialize)]
pub struct ResourceCursorsQuery {
    /// Path to a `.airway.yml`, relative to the workspace root.
    pub pipeline_ref: String,
}

#[derive(Serialize)]
pub struct ResourceCursorsResponse {
    /// Resources holding a cursor, sorted. Empty is a normal answer — a
    /// pipeline that has never run holds nothing, and there is nothing to
    /// rewind.
    pub resources: Vec<String>,
}

pub async fn airway_resource_cursors(
    State(AgenticRoutes { drivers, .. }): State<AgenticRoutes>,
    Extension(platform): Extension<Arc<dyn PlatformContext>>,
    AuthenticatedUserExtractor(_user): AuthenticatedUserExtractor,
    axum::extract::Query(q): axum::extract::Query<ResourceCursorsQuery>,
) -> Response {
    match drivers
        .airway
        .resource_cursors(platform, &q.pipeline_ref)
        .await
    {
        Ok(resources) => Json(ResourceCursorsResponse { resources }).into_response(),
        Err(e) => {
            let error = e.to_string();
            // The same mapping the two reset routes use, so a `pipeline_ref`
            // that 503s for the list cannot 400 for the reset that follows it.
            let response = reset_cursors_error_response(e);
            tracing::warn!(
                %error,
                pipeline_ref = %q.pipeline_ref,
                status = response.status().as_u16(),
                "airway_resource_cursors failed"
            );
            response
        }
    }
}

// ── POST /agentic-airway/reset-cursors ──────────────────────────────────────
//
// Rewind a pipeline's incremental cursors WITHOUT dropping anything it has
// landed, so a resource can be re-pulled from an earlier `default_start`. The
// non-destructive sibling of `/reset-schema`, which stays exactly as it is.
//
// `FleetOk`: it resolves a `pipeline_ref` through the compile boundary, takes
// the pipeline's lease and rewrites one state row — Postgres throughout, so a
// cursor can be rewound while the Factory is down. On a replica a ref the
// boundary cannot supply answers a retryable 503, never a 400.
//
// Authed. This one refuses rather than destroys, but a cursor is still
// production state.

#[derive(Deserialize)]
pub struct ResetCursorsRequest {
    /// Path to a `.airway.yml`, relative to the workspace root.
    pub pipeline_ref: String,
    /// Resources to rewind. Omitted or empty means **every** resource holding
    /// a cursor — deliberately the wider reading, because the narrower one
    /// ("nothing") would make an empty list a silent no-op on a route whose
    /// whole job is to change state.
    #[serde(default)]
    pub resources: Vec<String>,
    /// Proceed even though re-pulling would duplicate rows rather than
    /// converge. The reasons are logged server-side when this is used.
    #[serde(default)]
    pub force: bool,
}

#[derive(Serialize)]
pub struct ResetCursorsResponse {
    /// Resources whose cursor was cleared.
    pub cleared: Vec<String>,
    /// Resources named by the caller that held no cursor — never run, or a
    /// typo. Not an error, but the caller cannot tell those apart without it.
    pub not_held: Vec<String>,
}

/// The refusal, as JSON rather than a bare string: a client deciding whether
/// to retry with `force` needs the reasons enumerated, not a sentence to parse.
#[derive(Serialize)]
pub struct ResetCursorsRefusal {
    /// Always `"refused"`: the convergence judgement declined, and `force` may
    /// override it. What it declined *for* is per reason, in `refusals`.
    ///
    /// This used to read `"would_duplicate"` for every refusal, including the
    /// unscopeable-reset one, which makes no duplication claim at all — so a
    /// client auto-deciding on the code got that case backwards.
    pub error: &'static str,
    /// Every reason, rendered — one per entry of `refusals`, in the same order.
    pub reasons: Vec<String>,
    /// The same reasons, typed.
    pub refusals: Vec<RefusalReason>,
}

/// One reason a cursor reset was refused.
#[derive(Serialize)]
pub struct RefusalReason {
    /// `"would_duplicate"` — a table in scope appends on a re-pull — or
    /// `"unknown_ownership"` — a table no known resource claims, so the reset
    /// could not be narrowed to what was named.
    pub kind: &'static str,
    /// The table the reason is about.
    pub table: String,
    /// The reason, rendered; identical to the matching `reasons` entry.
    pub reason: String,
}

/// The port carries each refusal as the domain rendered it
/// (`CursorResetRefusal`'s `kind`, `table` and `Display`), so this is the same
/// reason it was when it read the domain type.
impl From<&CursorRefusal> for RefusalReason {
    fn from(r: &CursorRefusal) -> Self {
        Self {
            kind: r.kind,
            table: r.table.clone(),
            reason: r.reason.clone(),
        }
    }
}

/// The other `409`: something else — usually a run, possibly another reset —
/// holds the pipeline's single-flight lease. `message` says which.
///
/// Its own shape and code, not a `reasons` entry beside the convergence ones,
/// because it is not overridable by `force` — a client that offered the
/// override here would be offering a button that cannot work.
#[derive(Serialize)]
pub struct ResetCursorsPipelineRunning {
    /// Always `"pipeline_running"`.
    pub error: &'static str,
    /// The lease holder: a run id, or `cursor-reset:<uuid>` for another reset.
    pub run_id: String,
    pub message: String,
}

pub async fn reset_airway_cursors(
    State(AgenticRoutes { drivers, .. }): State<AgenticRoutes>,
    Extension(platform): Extension<Arc<dyn PlatformContext>>,
    AuthenticatedUserExtractor(_user): AuthenticatedUserExtractor,
    Json(req): Json<ResetCursorsRequest>,
) -> Response {
    let scope = if req.resources.is_empty() {
        CursorScope::AllResources
    } else {
        CursorScope::Resources(req.resources.clone())
    };

    match drivers
        .airway
        .reset_cursors(platform, &req.pipeline_ref, &scope, req.force)
        .await
    {
        Ok(cleared) => Json(ResetCursorsResponse {
            cleared: cleared.cleared,
            not_held: cleared.not_held,
        })
        .into_response(),
        // A refusal is not a failure: the request was well-formed and
        // understood, and the server declined to corrupt data. `409` rather
        // than `400` (the caller made no mistake) or `403` (this is not about
        // who they are) — the state of the resource conflicts with the action.
        Err(ResetCursorsError::Refused(refusals)) => {
            let refusals: Vec<RefusalReason> = refusals.iter().map(RefusalReason::from).collect();
            tracing::info!(
                pipeline_ref = %req.pipeline_ref,
                refused = refusals.len(),
                "reset_airway_cursors refused by the convergence judgement"
            );
            (
                StatusCode::CONFLICT,
                Json(ResetCursorsRefusal {
                    error: "refused",
                    reasons: refusals.iter().map(|r| r.reason.clone()).collect(),
                    refusals,
                }),
            )
                .into_response()
        }
        // `message` is pipeline's own rendering of the holder, which the
        // mirror carries as is: what this answered when it read the domain
        // error's `Display`.
        Err(ResetCursorsError::PipelineRunning { run_id, message }) => {
            tracing::info!(
                pipeline_ref = %req.pipeline_ref,
                held_by = %run_id,
                force = req.force,
                "reset_airway_cursors refused: the pipeline lease is held"
            );
            (
                StatusCode::CONFLICT,
                Json(ResetCursorsPipelineRunning {
                    error: "pipeline_running",
                    run_id,
                    message,
                }),
            )
                .into_response()
        }
        Err(e) => {
            let error = e.to_string();
            // Same mapping as `/reset-schema`, including `Retry-After` and the
            // error code on the 503, so the two reset routes cannot answer the
            // same condition differently. The two 409s are handled above.
            let response = reset_cursors_error_response(e);
            tracing::warn!(
                %error,
                pipeline_ref = %req.pipeline_ref,
                status = response.status().as_u16(),
                "reset_airway_cursors failed"
            );
            response
        }
    }
}
