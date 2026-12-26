//! Boundary test: background work does not creep back into the request path.
//!
//! ## Why a source-scanning test
//!
//! A `tokio::spawn` beside a handler is always the shortest path to "do this after
//! the response", and nothing objects to it at review time unless the reviewer already
//! knows what it costs on a fleet: the work dies with the pod that took the request
//! (a `Cloning` row that never finishes), or runs once per replica when it was meant
//! to run once (a seat sync, a sweep), and nothing can poll or retry it. The rule that
//! replaces it — long-running or fire-and-forget work is a `TaskSpec` on
//! `agentic_task_queue` (`crates/server/.claude/skills/oxy-task-spec-default`) — has been
//! written down since the fleet existed and was still being bypassed one reasonable
//! shortcut at a time. So the objection is made mechanical: a spawn in a file this
//! test does not list fails the build.
//!
//! ## The allowlist is the backlog, not an exemption list
//!
//! Every entry says what the spawn does and why it is still here. Most fall into
//! three kinds, and the reason names which:
//!
//! - **a queue executor's own task** — the `TaskExecutor` impl that *is* the queued
//!   path (`run_job` under a `tokio::spawn` inside `execute`). That is where a spawn
//!   belongs; the entry stays as long as the executor does.
//! - **a request's own SSE pump** — work that only feeds this request's stream and
//!   whose result reaches nobody else. The skill admits it ("per-request streaming
//!   aggregation that ends when the SSE connection closes"), and the entry has to
//!   SAY so, which is the brief's one hard requirement on the reason text.
//! - **`backlog:`** — work that outlives the request or belongs on exactly one pod.
//!   These are the entries that should disappear, each as a `TaskSpec` with an
//!   executor registered in `drivers/recovery.rs` and a line in
//!   `internal-docs/task-spec-registry.md`; the list going up is the signal.
//!
//! Adding an entry means editing this file and writing the reason down. That is the
//! point: it turns an invisible shortcut into a reviewable act.
//!
//! ## Scope and precision
//!
//! The walk covers the handler layer that went up into `oxy-server` with the
//! router (`server/src/{admin,router/middlewares}/**`; `crates/app/src/server/api/**` was walked
//! until decompose DEL deleted oxy-app), every `crates/api-*/src/**`
//! (`crates/app/src/integrations/**` too, until its last request path, the OAuth
//! connects, left for `oxy-api-workspace-config` on 2026-11-21), and the request-path
//! cores in `crates/world-model/core/src/{graph,cohort}/**` that the World Model handlers
//! call into, and `crates/custom-apps/core-runtime/src/tail/**`, the live tail's producing
//! half the `/fn` route and the tail stream run (lowered out of
//! `oxy-api-custom-apps`' `serve::custom_apps_tail` by custom-apps split B5): the handler layer, the surface crates `oxy-server` mounts, and the
//! handler bodies lowered out of them. Test code is out:
//! files under a `tests/` directory, `tests.rs` and `*_tests.rs` modules, the few
//! `#[cfg(test)] mod x;` files named in [`TEST_ONLY_FILES`], and every
//! `#[cfg(test)] mod … { … }` block (cut on rustfmt's column-0 `}`), so a test that
//! spawns its own fixture does not flag. The rule is deliberately that narrow: a
//! production handler can be *about* testing (`console_test.rs`,
//! `platform/self_test.rs`, `test_run.rs`) and must still be scanned. Comment lines
//! are dropped too, so prose about a spawn is not one. Only the two literal call
//! shapes are matched; `spawn_blocking` is a thread-pool hop for CPU work inside one
//! request and is not this rule's subject.

use std::fs;
use std::path::{Path, PathBuf};

/// The call shapes that put work on the runtime behind a handler's back.
const NEEDLES: &[&str] = &["tokio::spawn(", "tokio::task::spawn("];

/// Files permitted to spawn, and why. Paths are relative to the workspace `crates/`
/// root and so are crate-qualified (`server/src/…`, `tenancy/api/src/…`), one entry per
/// file. A custom-apps file is `@ca/<path inside the crate's src>`, whichever
/// custom-apps crate holds it (`custom_apps.rs`, the one list of those crates). A reason that begins `backlog:` is work that should become a `TaskSpec`.
///
/// **Shrinking this list is the migration.** Before adding to it, check you are not
/// taking the shortcut this test exists to object to.
const ALLOWED: &[(&str, &str)] = &[
    // ---- integrations (Slack, evals) — request paths outside src/server ----
    // The eval engine, `oxy-api-eval`'s since 2026-11-20 (was
    // `app/src/integrations/eval/builders/`).
    (
        "agentic/analytics-api/src/builders/mod.rs",
        "the CLI eval runner (`oxy test`): runs the eval and drains its event \
         buffer to the terminal handler, both awaited before it returns. No HTTP \
         request and no fleet; the work ends with the command",
    ),
    (
        "agentic/analytics-api/src/builders/target_agentic.rs",
        "only pumps this run's own event channel: tallies token usage off the \
         agent's events and is awaited before the target returns",
    ),
    (
        "slack/api/src/events/agentic_bridge.rs",
        "only pumps this run's own event channel: translates the agent's events \
         into renderer items and is awaited before the run returns",
    ),
    (
        "slack/api/src/events/execution.rs",
        "drives one Slack agent run beside the renderer that drains its channel, \
         awaited in the same function. The run reads its agent by ref from the \
         compiled revision, so it is pod-agnostic; the backlog is the caller's \
         detach (below), not this",
    ),
    (
        "slack/api/src/webhooks/events.rs",
        "backlog: answers Slack's 3-second ack and runs the event (an agent run) \
         after the response. A pod that dies mid-run loses that reply; a \
         TaskSpec would make it durable. `seen_events` dedups Slack's retries",
    ),
    (
        "slack/api/src/webhooks/handlers/pick_workspace.rs",
        "backlog: the workspace-picker button acks, then runs the held question \
         after the response. Same shape and fix as `webhooks/events.rs`",
    ),
    (
        "slack/api/src/webhooks/handlers/submit_workspace_picker.rs",
        "backlog: the picker modal's submit acks, then dispatches the held \
         question after the response. Same shape and fix as `webhooks/events.rs`",
    ),
    (
        "slack/api/src/webhooks/handlers/view_sql_artifacts.rs",
        "backlog: the View-SQL button acks, then uploads the run's SQL files to \
         the thread. Best effort, re-clickable; a TaskSpec would make it durable",
    ),
    (
        "slack/api/src/boot.rs",
        "backlog: not a request path. `oxy serve` calls it once at boot (it moved \
         here from `oxy-app`'s `cli/commands/serve.rs`). The \
         Socket Mode loop is per-process like the socket it holds; the hourly \
         sweep of `slack_oauth_states` / `slack_seen_events` runs on every \
         replica, harmlessly (idempotent deletes). A global tick would run it once",
    ),
    (
        "slack/api/src/socket_mode/client.rs",
        "backlog: socket mode (local development) acks each envelope on the \
         socket, then dispatches it. Per-process by nature, like the socket; \
         the dispatched run is the same backlog as `webhooks/events.rs`",
    ),
    // ---- oxy-app: the handler layer ----
    (
        // `oxy-api-threads` since 2026-11-16 (was `app/src/server/api/chat/`),
        // started through the `chat_delivery_listener` background seam.
        "threads/api/src/chat/delivery.rs",
        "process-wide chat LISTEN/NOTIFY listener, started once per process behind a \
         OnceLock, plus the tokio_postgres connection driver its notifications arrive \
         through. Per-process by nature (it feeds this pod's in-memory subscribers), \
         not a request's work and not queueable",
    ),
    (
        "metric-monitoring/api/src/metric_anomalies/scan.rs",
        "backlog: a manually fired monitor scan runs in the request's process, writes \
         its run row's final status itself and answers over a oneshot the handler \
         waits ~55 s on. The run row exists already; the scan should be the \
         scheduled monitor-scan TaskSpec enqueued with trigger=manual",
    ),
    (
        // Out of `oxy-app`'s `server/anomaly_notify/` (not scanned there) on
        // 2026-11-21.
        "metric-monitoring/api/src/anomaly_notify/executor.rs",
        "a queue executor's own task: `AnomalyNotifyExecutor::execute` runs the \
         insights delivery under a spawn and reports through the task's channels",
    ),
    (
        "metric-monitoring/api/src/monitor_backfill.rs",
        "a queue executor's own task: `MonitorBackfillExecutor::execute` runs one forecast \
         history backfill under a spawn and reports through the task's channels",
    ),
    (
        "metric-monitoring/api/src/anomaly_retention.rs",
        "`spawn` is a fleet job (started on every worker, run by the one that claims \
         the interval in `fleet_job_claims`): the hourly anomaly retention pass; it is \
         not on a request path",
    ),
    (
        "@ca/agent_ask/start.rs",
        "drives a custom-app ask in the request's process when `AskAdmission` refuses \
         the queue (an app's staging host); every other ask is queued. Documented in \
         worker-fleet.md § Agent asks; the staging case is the remaining backlog",
    ),
    (
        "@ca/automation_run/mod.rs",
        "backlog: `spawn_periodic_sweep`, a ten-minute cleanup loop started at boot on \
         every pod. Idempotent, so duplicates only race, but it is a racy singleton \
         (worker-fleet.md) that belongs on the scheduled queue",
    ),
    (
        "@ca/automation_run/executor.rs",
        "a queue executor's own task: `custom_app_procedure_run` runs its job under a \
         spawn bound to the custom-app Sentry hub",
    ),
    (
        "@ca/automation_run/executor/heartbeat.rs",
        "a claimed task's heartbeat ticker, beside the executor that owns the claim. \
         Lives exactly as long as the claim does; stopping it is the executor's job",
    ),
    (
        "identity/api/src/sign_in/ops.rs",
        "backlog: sends the magic-link email after the response; a pod that dies here \
         loses one email and the person requests another. A TaskSpec would make the \
         send durable and retryable",
    ),
    (
        "identity/api/src/user_tokens/device_login.rs",
        "sub-second fire-and-forget off the request's clock: `tell_approver` counts \
         the pending device logins and queues the notification through \
         `ctx.notify`'s delivery task — the durable part is already on the queue; the \
         spawn only keeps the start's timing constant",
    ),
    (
        "world-model/api/src/graph/handlers.rs",
        "only pumps this request's own SSE stream: filter counts and instance detail \
         each run their warehouse queries concurrently inside one spawned task and send \
         every result over the response's channel; nothing is persisted and the task \
         ends with the last query",
    ),
    // ---- oxy-world-model: request-path cores lowered from the handlers ----
    (
        "world-model/core/src/graph/breakdown.rs",
        "only pumps this request's own SSE stream: the measure breakdown runs its \
         view-group queries concurrently inside one spawned task and sends each \
         node's value over the response's channel; nothing is persisted and the task ends with the \
         last query",
    ),
    // ---- api-world-model ----
    (
        "world-model/api/src/video.rs",
        "backlog: the UniFi camera watcher (`spawn_camera_watcher`), a polling loop \
         meant to start once per process with the API key. Nothing calls it today \
         (it moved here from `oxy-app`'s `api/video.rs` on 2026-11-15 uncalled); \
         started, it would run once per replica when it should run once, so a \
         scheduled TaskSpec on the singleton role is the fix, or deleting it",
    ),
    (
        "world-model/api/src/events.rs",
        "process-lifetime loops started once per process by the surface's background \
         seam behind OnceLocks, not a request's work: the tailer fanning new \
         `world_model_events` rows onto this pod's in-memory buses (per pod by \
         definition) and the retention reaper. The reaper is idempotent so duplicates \
         only race, but it could be a scheduled TaskSpec: backlog. (The outbox writer \
         moved down to `oxy-world-model`, below this rule's roots.)",
    ),
    // ---- api-automations (2026-11-15, out of oxy-app's `server/api`) ----
    (
        "agentic/automation-api/src/schedules.rs",
        "backlog: a manual `run_now` of a monitor scan drives the run in this \
         process, registered in the handler's RuntimeState for cancel and SSE. The \
         scheduled firing of the same work is already a queued task; the manual fire \
         should enqueue the same TaskSpec, as the health check's now does",
    ),
    // ---- api-workspace-config (2026-11-15, out of oxy-app's `server/api`) ----
    (
        "workspace-config/api/src/database.rs",
        "only pumps this request's own SSE stream: the onboarding schema inspection \
         (`POST /databases/inspect`) sends each database's progress and a final \
         result over the response's channel and persists nothing; a dropped stream \
         wastes at most one inspection. (The Add-database connection probe and its \
         Snowflake relays this entry also named went with the IDE's Add-database \
         flow before the move.)",
    ),
    // ---- api-previews (2026-11-14, out of oxy-app's `server::previews`) ----
    (
        "previews/api/src/analyze.rs",
        "a queue executor's own task: `PreviewAnalyzeExecutor::execute` runs the \
         change check under a spawn and reports through the task's channels",
    ),
    (
        "previews/api/src/analyze/live.rs",
        "drives a tokio-postgres connection for the change check's own read of the \
         live tables; it ends when the client drops, inside the executor's task",
    ),
    (
        "previews/api/src/compare/executor.rs",
        "a queue executor's own task: `PreviewCompareExecutor::execute` runs the \
         compare under a spawn and reports through the task's channels",
    ),
    (
        "previews/api/src/ddl_airhouse.rs",
        "drives the tokio-postgres connection of the preview schema DDL's system \
         Writer; it ends when the client drops, which is when the DDL call (the \
         schema registry's create, or the drop executor's task) returns. Moved here \
         from `oxy-previews`, which this scan did not read, in domain D",
    ),
    (
        "previews/api/src/drop/mod.rs",
        "a queue executor's own task: `PreviewSchemaDropExecutor::execute` runs the \
         drop under a spawn and reports through the task's channels",
    ),
    (
        "previews/api/src/maintenance.rs",
        "the TTL sweep's process-lifetime loop, started once by the surface's \
         background seam (`preview_maintenance`), not a request's work. Row writes \
         and queue inserts only, idempotent across replicas",
    ),
    // ---- api-notifications ----
    (
        "notifications/api/src/inbox_retention.rs",
        "`spawn` is a fleet job (started on every worker, run by the one that claims \
         the interval in `fleet_job_claims`): the hourly inbox retention pass; it is \
         not on a request path",
    ),
    (
        "notifications/api/src/settings/summary_task.rs",
        "a queue executor's own task: `QuietSummaryExecutor::execute` runs the summary \
         under a spawn and reports through the task's channels",
    ),
    (
        "notifications/api/src/task.rs",
        "a queue executor's own task: `NotificationDeliverExecutor::execute` delivers \
         under a spawn and reports through the task's channels",
    ),
    // ---- api-eval ----
    (
        "agentic/analytics-api/src/runs/executor.rs",
        "a queue executor's own task: the `eval_run` kind runs the eval under a spawn \
         that answers cancel and always sends a terminal outcome",
    ),
    // ---- api-workspace-health ----
    (
        "workspace-health/api/src/executor.rs",
        "a queue executor's own task: `HealthEvalTaskExecutor::execute` runs the \
         health eval under a spawn and reports through the task's channels",
    ),
    // ---- api-semantic ----
    (
        "semantic-model/api/src/preagg_executor.rs",
        "a queue executor's own task: `PreaggTaskExecutor::execute` runs the \
         `preagg_cycle` under a spawn and reports through the task's channels \
         (out of oxy-workspace-runtime in depth E2)",
    ),
    // ---- api-tenancy ----
    (
        "tenancy/api/src/admin/orgs/create.rs",
        "backlog: sends the first owner's invitation email after the org is created. \
         The invitation row is committed; the send is best effort and should be a \
         durable delivery task",
    ),
    (
        "tenancy/api/src/organizations/invitation_handlers.rs",
        "backlog: the two invitation-email sends, each spawned off its handler so the \
         request does not wait on the mail provider. They should be durable delivery tasks",
    ),
    (
        "tenancy/api/src/partner_console/orgs.rs",
        "backlog: sends the invitation email for the org a partner just created; the \
         row is committed and a send failure never fails the request",
    ),
    (
        "tenancy/api/src/partner_console/write.rs",
        "backlog: sends an invitation email from the partner console, same shape as \
         `partner_console/orgs.rs`",
    ),
    (
        "tenancy/api/src/workspace_provisioning.rs",
        "detaches the Airhouse tenant provision from the request's timeout so the \
         remote create and the local `airhouse_tenants` insert always finish together \
         (a half-done pair leaves a tenant no later `ensure_tenant` can adopt). The \
         request waits on it, so it is not fire-and-forget; a timeout hands the rest \
         to first-need provisioning",
    ),
    // ---- api-custom-apps ----
    (
        "@ca/admin/apps/storage.rs",
        "backlog: the storage sweep an admin triggers, guarded by a process-local \
         SWEEP_IN_FLIGHT so one pod runs one at a time — which is exactly the \
         per-process guard a queue's claim would replace",
    ),
    (
        "@ca/events/app_events/relay.rs",
        "the queue executor's own task (`RelayExecutor`)",
    ),
    (
        "@ca/events/app_events/relay/sweep.rs",
        "`spawn_sweep` is a fleet job (started on every worker, run by the one that \
         claims the interval in `fleet_job_claims`) and only queues relay tasks",
    ),
    (
        "@ca/events/app_events/table_watch/mod.rs",
        "`spawn_sweep` is a fleet job (started on every worker, run by the one that \
         claims the interval in `fleet_job_claims`) and only queues tracker tasks (and \
         copies new events to the event log); the second spawn is the queue executor's \
         own task (`TrackExecutor`)",
    ),
    (
        "@ca/custom_apps_functions/read_plane/lake_sweep.rs",
        "`spawn_sweep` is a fleet job (started on every worker, run by the one that \
         claims the interval in `fleet_job_claims`): it reads the apps' lake change \
         feeds and sends read-plane invalidations; it is not on a request path",
    ),
    (
        "@ca/planes/app_cache_notify.rs",
        "the sender of the app resolution cache's fan-out, started once per process \
         by the `custom_app_cache_broadcast` background seam: it drains the drops this \
         process's mutations queued and `NOTIFY`s them. Per-process by nature (the \
         queue is in this process's memory), a one-statement send, not queueable",
    ),
    (
        "@ca/rooms/bus.rs",
        "the sender of the realtime rooms' fan-out, started once per process by the \
         `custom_app_rooms` background seam: it drains what this process's people did \
         and `NOTIFY`s it. Per-process by nature (the rooms are in this process's \
         memory), a one-statement send, not queueable",
    ),
    (
        "@ca/fn_events/listener.rs",
        "process-wide read-plane LISTEN/NOTIFY listener, started once per process by \
         the `custom_app_fn_events_listener` background seam, plus the tokio_postgres \
         connection driver its notifications arrive through. Per-process by nature (it \
         feeds this pod's read-plane cache and fn-events streams), not a request's \
         work and not queueable",
    ),
    (
        "@ca/events/app_events/retention.rs",
        "`spawn_retention` is a fleet job (started on every worker, run by the one \
         that claims the interval in `fleet_job_claims`); it is not on a request path",
    ),
    (
        "@ca/app_function_executor.rs",
        "a queue executor's own task: the function job runs under a spawn bound to \
         the custom-app Sentry hub",
    ),
    (
        "@ca/admin/catalog_installs/sweep.rs",
        "`spawn_sweep` is a fleet job (started on every worker, run by the one that \
         claims the interval in `fleet_job_claims`): it installs default catalog apps \
         and brings waiting installs' stores up to date; it is not on a request path",
    ),
    (
        "@ca/custom_apps_env_branch/queue.rs",
        "a queue executor's own task: `EnvBranchExecutor::execute`",
    ),
    (
        "@ca/custom_apps_functions/failure_page.rs",
        "a deliberate, documented departure at the site: one capped post whose \
         delivery the claim row already tracks; a replica that dies here leaves the \
         claim unsent, it goes stale and the next failure sends it",
    ),
    (
        "@ca/executor.rs",
        "a queue executor's own task: `BuildChecksExecutor::execute`",
    ),
    (
        "@ca/production/followup.rs",
        "a queue executor's own task: `ProductionFailedExecutor::execute`",
    ),
    (
        "@ca/ai/executor.rs",
        "a queue executor's own task: `BuildChecksAiExecutor::execute`, bound to the \
         custom-app Sentry hub",
    ),
    (
        "@ca/host/held_log.rs",
        "detached write of a staging invocation's held side effects, so the record \
         lands even when the caller's future is dropped mid-await. Sub-second, one row",
    ),
    (
        "@ca/custom_apps_functions/handoff.rs",
        "the copies of one app call's files, awaited by the call that starts them: a task \
         so that a caller who stops waiting cannot leave a copy landing after the cleanup. \
         The file's other spawn (`runtime.spawn`, which this scan does not match) deletes \
         the copies of a call that was dropped; a replica that dies there leaves at most one \
         call's files (50 MiB), which only a retention rule of the callee's over `from/` \
         removes",
    ),
    (
        "@ca/custom_apps_functions/mod.rs",
        "the invocation's cancellation watchdog: polls `cancel_requested_at` for the \
         life of one function invocation and ends with it",
    ),
    (
        "@ca/runtime/decision_bridge.rs",
        "the broker for one decision module's host calls: runs while its isolate holds a \
         sender and ends the invocation when the isolate thread ends",
    ),
    (
        "@ca/runtime/sandbox.rs",
        "per-invocation plumbing of a function's sandbox child: the reader and writer of \
         one child's socket, which end when the socket closes, and the child is killed \
         when the run ends (`launch::ChildEnd`); bound to the request's Sentry hub",
    ),
    (
        "@ca/runtime/sandbox/parent.rs",
        "per-invocation plumbing of a function's sandbox child: the session relaying one \
         child's frames to the broker, and the wait for one host call's reply; each ends \
         with the child, which the run kills or reaps. Bound to the request's Sentry hub",
    ),
    (
        "@ca/runtime/sandbox/pool.rs",
        "the sandbox pool's refill task, started once on the first sandboxed run: it only \
         starts idle children ahead of demand and persists nothing, as the warm pool's \
         refill thread does for in-process isolates",
    ),
    (
        "@ca/runtime/sandbox/process.rs",
        "the reaper of one sandbox child process, on the long-lived spawner thread's own \
         runtime, not the request's: it holds the child until it exits, killing it when \
         the run no longer wants it, so no child is ever left running",
    ),
    (
        "@ca/runtime/host_call_task.rs",
        "one host call dispatched off the isolate thread, for the invocation that made \
         it; ends when the call answers",
    ),
    (
        "@ca/custom_apps_migrations/airhouse.rs",
        "the tokio_postgres connection driver for the migration's own client; ends \
         when the client is dropped at the end of the apply",
    ),
    (
        "@ca/custom_apps_nonproduction/staging_task_executor.rs",
        "a queue executor's own task: `StagingMigrationsExecutor::execute`",
    ),
    (
        "@ca/custom_apps_sandboxes/maintenance.rs",
        "backlog: the detached sandbox-maintenance loop started at boot; it enqueues \
         the teardowns (which are queued tasks) but the tick itself runs on every pod",
    ),
    (
        "@ca/custom_apps_sandboxes/migrations_task.rs",
        "a queue executor's own task: `SandboxMigrationsExecutor::execute`",
    ),
    (
        "@ca/custom_apps_sandboxes/oltp_task.rs",
        "a queue executor's own task: `SandboxOltpExecutor::execute`",
    ),
    (
        "@ca/custom_apps_sandboxes/teardown_executor.rs",
        "a queue executor's own task: `SandboxTeardownExecutor::execute`",
    ),
    (
        "@ca/tail/producer.rs",
        "only pumps this request's own SSE stream: follows one invocation's log for \
         the stream that opened it, under that request's hub",
    ),
    (
        "@ca/tail/watchers.rs",
        "holds the watcher row's lease for as long as the request's stream is open; \
         the renewals belong to that request and stop with it",
    ),
    (
        "@ca/custom_apps_tail/listener.rs",
        "process-wide LISTEN connection for the function log tail, started once, plus \
         its connection driver. Per-process by nature: it feeds this pod's streams",
    ),
    (
        "@ca/admin/custom_apps_usage_backfill.rs",
        "`spawn_sweep` is a fleet job (started on every worker, run by the one that \
         claims the interval in `fleet_job_claims`) and only queues tasks; the \
         second spawn is the queue executor's own task (`UsageBackfillExecutor`)",
    ),
    (
        "@ca/admin/custom_apps_usage_purge.rs",
        "a queue executor's own task: `UsagePurgeExecutor::execute` runs the \
         `custom_app_usage_purge` job under a spawn, as the usage backfill's \
         executor does",
    ),
    (
        "@ca/insights_ai/digest_sweep.rs",
        "`spawn_periodic_sweep` is a fleet job (started on every worker, run by the \
         one that claims the interval in `fleet_job_claims`) and only queues the \
         window's digest tasks",
    ),
    (
        "@ca/replay/forget_executor.rs",
        "a queue executor's own task: `ReplayForgetExecutor::execute` runs the \
         `custom_app_replay_forget` follow-up pass of a recording delete, bound to \
         the custom-app Sentry hub",
    ),
    (
        "@ca/insights_ai/executor.rs",
        "a queue executor's own task: `InsightsAiExecutor::execute`, bound to the \
         custom-app Sentry hub",
    ),
    (
        "@ca/oltp/oltp_changes/relay/executor.rs",
        "a queue executor's own task: `RelayExecutor::execute` runs the \
         `oltp_changes_relay` pass under a spawn that answers cancel and always \
         sends a terminal outcome, a panic included",
    ),
    (
        "@ca/oltp/oltp_changes/relay/sweep.rs",
        "`spawn_sweep` and `spawn_weekly` are fleet jobs (started on every worker, \
         run by the one that claims the interval in `fleet_job_claims`) and only \
         queue relay tasks or nudge marks; neither is on a request path",
    ),
    // ---- api-experiment ----
    (
        "experiment/api/src/experiment/check/executor.rs",
        "a queue executor's own task: `ExperimentCheckExecutor::execute`",
    ),
    (
        "experiment/api/src/experiment/estimate/mod.rs",
        "a queue executor's own task: `ExperimentEstimateExecutor::execute`",
    ),
    (
        "experiment/api/src/experiment/executor.rs",
        "a queue executor's own task: `ExperimentPriceExecutor::execute`",
    ),
    (
        "experiment/api/src/experiment/interim/mod.rs",
        "a queue executor's own task: `ExperimentInterimExecutor::execute`",
    ),
    (
        "experiment/api/src/simulation/mod.rs",
        "a queue executor's own task: `SimulationTaskExecutor::execute`",
    ),
    // ---- api-airdynamic ----
    (
        "airdynamic/api/src/score_task.rs",
        "a queue executor's own task: `ScoreExecutor::execute` runs one score run under a \
         spawn and reports through the task's channels",
    ),
    (
        "airdynamic/api/src/record_task.rs",
        "a queue executor's own task: `RecordExecutor::execute` runs one record command under \
         a spawn and reports through the task's channels",
    ),
    (
        "airdynamic/api/src/gate_task.rs",
        "a queue executor's own task: `GateExecutor::execute` replays one build under a spawn \
         and reports through the task's channels",
    ),
    (
        "airdynamic/api/src/module/watchdog.rs",
        "a module call's time-limit watchdog, spawned under the score executor's own task: \
         it terminates the world module's isolate at `OXY_AIRDYNAMIC_MODULE_SECS` and is \
         aborted when the call returns; it persists nothing",
    ),
    // ---- api-decision ----
    (
        "decision/api/src/decision/executor.rs",
        "a queue executor's own task: `DecisionRunExecutor::execute`",
    ),
    (
        "decision/api/src/decision/hooks.rs",
        "the run's deadline watchdog, spawned by the queue executor's own task and \
         aborted when that run ends",
    ),
    (
        "decision/api/src/decision/retention.rs",
        "`spawn` is a fleet job (started on every worker, run by the one that claims \
         the interval in `fleet_job_claims`): the hourly decision retention pass; it is \
         not on a request path",
    ),
];

/// The `crates/` root, found by walking up to `Cargo.lock` ([`crate::crates_root`]).
fn crates_root() -> &'static Path {
    static ROOT: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(crate::crates_root);
    &ROOT
}

/// The trees this rule covers: the handler layer and every surface crate.
fn scan_roots() -> Vec<PathBuf> {
    let crates = crates_root();
    // `app/src/integrations` was a root while it held request paths outside
    // the handler layer: Slack's (`oxy-api-slack` now), the eval runner's
    // (`oxy-api-eval`) and last the OAuth connects (`oxy-api-workspace-config`,
    // 2026-11-21), each covered as an `api-*` crate below. The directory is gone.
    // `app/src/server/api`, oxy-app's handler layer, was the first root until
    // decompose DEL deleted the crate (2026-11-25); no handler was left in it.
    let mut roots = vec![
        // What of `app/src/server/api` went up into `oxy-server` with the router
        // (decompose LIFT, 2026-11-23): the console shell and the router-only
        // middlewares. Not the
        // rest of `router/`: route assembly was never this rule's layer.
        crates.join("server/src/admin"),
        crates.join("server/src/router/middlewares"),
        // The World Model graph and cohort cores, lowered out of oxy-app's
        // handlers into `oxy-world-model`: still request paths, so still this
        // rule's. The rest of that crate (the live-feed outbox writer) is
        // process plumbing, not a handler, and stays outside.
        crates.join("world-model/core/src/graph"),
        crates.join("world-model/core/src/cohort"),
        // The live tail's producing half, lowered out of the custom-apps
        // surface's `serve::custom_apps_tail` into `oxy-custom-apps` (custom-apps
        // split B5), then cut with it into `oxy-custom-apps-runtime` (C3): the
        // follower every `/fn` call starts and the lease a tail stream holds are
        // still request paths. The rest of that crate is not walked.
        crates.join("custom-apps/core-runtime/src/tail"),
        // The function host, cut out of the functions surface in custom-apps
        // functions split F5: every `ctx.*` call a route invocation makes runs
        // there, so it is the request path though it mounts no route (the
        // custom-apps list calls it no surface).
        crates.join("custom-apps/host/src"),
        // The V8 isolates a `/fn` request runs in (the broker's host-call
        // tasks, the decision bridge), cut out of the functions surface into
        // `oxy-custom-apps-isolate` with custom-apps functions split F4: still
        // the request path it was there, so still walked, whole.
        crates.join("custom-apps/isolate/src"),
    ];
    let mut surfaces: Vec<PathBuf> = crate::surface_crates()
        .into_iter()
        .map(|s| s.dir.join("src"))
        .filter(|p| p.is_dir())
        .collect();
    surfaces.sort();
    roots.extend(surfaces);
    roots
}

/// Every `*.rs` under `dir`, recursively.
fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// `path` relative to the `crates/` root, `/`-separated — the form `ALLOWED` is written in.
fn rel_of(path: &Path) -> String {
    path.strip_prefix(crates_root())
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

/// `source` with every `#[cfg(test)] mod … { … }` block and every comment line
/// blanked (not removed, so line numbers in a report still point at the file).
/// rustfmt closes a top-level module with a `}` in column 0, and that is the cut.
fn production_lines(source: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut lines = source.lines().peekable();
    while let Some(line) = lines.next() {
        if line == "#[cfg(test)]"
            && lines
                .peek()
                .is_some_and(|next| next.starts_with("mod ") && next.ends_with('{'))
        {
            out.push("");
            for inner in lines.by_ref() {
                out.push("");
                if inner == "}" {
                    break;
                }
            }
            continue;
        }
        out.push(if line.trim_start().starts_with("//") {
            ""
        } else {
            line
        });
    }
    out
}

/// Production spawn sites in `path`: `(line number, line text)`.
fn spawn_sites(path: &Path) -> Vec<(usize, String)> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    production_lines(&text)
        .iter()
        .enumerate()
        .filter(|(_, line)| NEEDLES.iter().any(|n| line.contains(*n)))
        .map(|(i, line)| (i + 1, line.trim().to_string()))
        .collect()
}

/// Files that compile only under `cfg(test)` without saying so in their name: each
/// is declared `#[cfg(test)] mod x;` by its parent. Named here rather than matched
/// by a looser pattern, so a production file that merely mentions testing in its
/// name (`console_test.rs`, `self_test.rs`) stays in scope.
const TEST_ONLY_FILES: &[&str] = &["@ca/runtime/test_calls.rs", "@ca/sdk_testing_drift.rs"];

/// A file that only ever compiles under `cfg(test)`: anything under a `tests/`
/// directory, a `tests.rs` / `*_tests.rs` module, or one of [`TEST_ONLY_FILES`].
fn is_test_file(rel: &str) -> bool {
    let mut parts = rel.split('/').peekable();
    let mut name = "";
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            name = part;
        } else if part == "tests" {
            return true;
        }
    }
    let stem = name.trim_end_matches(".rs");
    stem == "tests"
        || stem.ends_with("_tests")
        || TEST_ONLY_FILES.contains(&crate::custom_apps::neutral(rel).as_str())
}

/// The files this rule reads: production sources under the scan roots.
fn scanned_files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    for root in scan_roots() {
        rust_sources(&root, &mut files);
    }
    files.retain(|f| !is_test_file(&rel_of(f)));
    files.sort();
    files
}

/// The file an `ALLOWED` entry names. A neutral custom-apps entry (`@ca/…`)
/// resolves through the one crate list: a file in none of the listed crates comes
/// back as a path that does not exist (the tolerated, noted case below), and one
/// in several is a panic, since the entry would exempt both.
fn allowed_path(allowed: &str) -> PathBuf {
    if allowed.starts_with(crate::custom_apps::NEUTRAL) {
        let hits = crate::custom_apps::find(allowed);
        assert!(
            hits.len() <= 1,
            "ALLOWED entry {allowed} is ambiguous, it names {hits:?}"
        );
        return hits
            .into_iter()
            .next()
            .unwrap_or_else(|| crates_root().join(allowed));
    }
    crates_root().join(allowed)
}

/// An entry nothing under it still needs is not backlog, it is an open door: the
/// file keeps its exemption for whatever is written there next, and the list stops
/// saying what is left to migrate. So every entry must still cover a spawn, and one
/// that does not is removed in the change that made it unnecessary.
///
/// A listed file that no longer exists is tolerated, and said so on stderr: an
/// entry's file can be deleted by one PR while the entry lives in another, and a
/// build that fails on the merge order of two unrelated PRs protects nothing. The
/// entry is dead until someone removes it; a new file at that exact path would
/// inherit it, which is why this is a note and not silence.
#[test]
fn every_allowlist_entry_still_covers_a_spawn() {
    let mut stale = Vec::new();
    for (allowed, _) in ALLOWED {
        let path = allowed_path(allowed);
        if !path.exists() {
            eprintln!(
                "handler_spawns: ALLOWED lists crates/{allowed}, which no longer exists; \
                 remove the entry"
            );
            continue;
        }
        if spawn_sites(&path).is_empty() {
            stale.push(*allowed);
        }
    }
    assert!(
        stale.is_empty(),
        "ALLOWED names {} entr(ies) whose file no longer spawns anything: {stale:?}. \
         Remove them — an exemption nothing needs is one the next shortcut inherits.",
        stale.len()
    );
}

#[test]
fn allowlist_entries_are_files_named_once() {
    let mut seen = std::collections::HashSet::new();
    for (allowed, reason) in ALLOWED {
        assert!(seen.insert(*allowed), "ALLOWED names {allowed} twice");
        assert!(
            allowed.ends_with(".rs"),
            "ALLOWED entries are files, one per file, not prefixes: {allowed}"
        );
        assert!(
            reason.len() > 40,
            "the reason for {allowed} is too short to be one: say what the spawn does \
             and why it is still here"
        );
    }
}

#[test]
fn handlers_do_not_spawn_outside_the_allowlist() {
    let files = scanned_files();
    // 300 is a floor, not a target: ~740 today. It only has to stay below the real
    // count, so a surface that moves out of this workspace lowers it rather than
    // chasing it upward.
    assert!(
        files.len() > 300,
        "expected to scan the handler layer and every api-* crate, found only {} files — \
         the walk is broken, and a boundary test that silently scans nothing is worse \
         than no test",
        files.len()
    );
    assert!(
        files
            .iter()
            .any(|f| rel_of(f).starts_with("server/src/admin/")),
        "walk did not cover oxy-server's handler layer (the console shell)"
    );
    assert!(
        files
            .iter()
            .any(|f| rel_of(f).starts_with("server/src/router/middlewares/")),
        "walk did not cover oxy-server's router-only middlewares"
    );
    let surface_srcs: Vec<PathBuf> = crate::surface_crates()
        .into_iter()
        .map(|s| s.dir.join("src"))
        .collect();
    assert!(
        files
            .iter()
            .any(|f| surface_srcs.iter().any(|src| f.starts_with(src))),
        "walk did not cover any api-* surface crate"
    );
    assert!(
        files
            .iter()
            .any(|f| rel_of(f).starts_with("slack/api/src/")),
        "walk did not cover the Slack request path"
    );
    for dir in crate::custom_apps::surface_dirs() {
        let prefix = format!("{dir}/src/");
        assert!(
            files.iter().any(|f| rel_of(f).starts_with(&prefix)),
            "walk did not cover the custom-apps surface crate {dir}"
        );
    }
    assert!(
        files
            .iter()
            .any(|f| rel_of(f).starts_with("custom-apps/host/src/")),
        "walk did not cover the function host (custom-apps/host)"
    );
    assert!(
        files
            .iter()
            .any(|f| rel_of(f).starts_with("custom-apps/isolate/src/runtime/")),
        "walk did not cover the V8 isolates (oxy-custom-apps-isolate)"
    );

    let mut violations = Vec::new();
    for path in &files {
        let rel = rel_of(path);
        let neutral = crate::custom_apps::neutral(&rel);
        if ALLOWED
            .iter()
            .any(|(allowed, _)| *allowed == rel || *allowed == neutral)
        {
            continue;
        }
        for (line, text) in spawn_sites(path) {
            violations.push(format!("  crates/{rel}:{line}\n    found: {text}"));
        }
    }

    assert!(
        violations.is_empty(),
        "\n{} spawn site(s) in the request path outside the allowlist:\n\n{}\n\n\
         Long-running or fire-and-forget work in a handler is a `TaskSpec` on \
         `agentic_task_queue`, not a `tokio::spawn`: a spawn dies with the pod that \
         took the request, runs once per replica when it was meant to run once, and \
         nothing can poll or retry it. Invoke the `oxy-task-spec-default` skill \
         (`crates/server/.claude/skills/`): add the kind, its executor (registered in \
         `drivers/recovery.rs`), an idempotency key, and its line in \
         `internal-docs/task-spec-registry.md`, then enqueue from the handler.\n\n\
         A spawn that only drives this request's own SSE stream — feeds the response's \
         channel, persists nothing, ends when the queries do — is admitted, but its \
         ALLOWED entry in crates/tooling/guards/tests/integration/handler_spawns.rs must SAY so. A queue \
         executor's own task says that too. Writing the reason down is the cost of \
         admission.\n",
        violations.len(),
        violations.join("\n\n")
    );
}

#[cfg(test)]
mod scanner_tests {
    use super::*;

    #[test]
    fn a_test_module_and_comments_are_cut_but_lines_keep_their_numbers() {
        let src = "fn a() {\n    tokio::spawn(x);\n}\n// tokio::spawn(in a comment)\n\
                   #[cfg(test)]\nmod tests {\n    fn t() { tokio::spawn(y); }\n}\n\
                   fn b() { tokio::task::spawn(z); }\n";
        let lines = production_lines(src);
        assert_eq!(lines.len(), src.lines().count());
        let hits: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter(|(_, l)| NEEDLES.iter().any(|n| l.contains(*n)))
            .map(|(i, _)| i + 1)
            .collect();
        assert_eq!(hits, vec![2, 9]);
    }

    #[test]
    fn only_real_test_files_are_out_of_scope() {
        for test in [
            "app/src/server/api/foo/tests.rs",
            "app/src/server/api/foo/bar_tests.rs",
            "app/src/server/api/foo/tests/cases.rs",
            "@ca/runtime/test_calls.rs",
        ] {
            assert!(is_test_file(test), "{test} is test code");
        }
        // A handler that is *about* testing is production code and stays scanned.
        for production in [
            "notifications/api/src/console_test.rs",
            "notifications/api/src/platform/self_test.rs",
            "app/src/server/api/test_run.rs",
            "app/src/server/api/contests.rs",
        ] {
            assert!(!is_test_file(production), "{production} is production code");
        }
    }
}
