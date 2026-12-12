//! Promote checks: every build that reaches a custom app's staging is
//! checked automatically, and the results stay on the build
//! (`app_build_checks`), for the console's Live build card and Releases and
//! for `oxyc checks show`. The living contract is
//! `internal-docs/custom-app-sandboxes.md` § "Promote checks".
//!
//! **A sibling of `oxy-api-custom-apps`** (domain CA3, 2026-12-02), mounted by
//! `oxy-server`: it never names that crate. What it needs from there arrives
//! through three required ports in `oxy-custom-apps`, whose adapters
//! `oxy-server` wires: the check-run starter ([`BuildChecksState`], for the
//! `functions` check), the production diff (the advisory summary's, on
//! [`ai::executor::BuildChecksAiExecutor`]) and the unattended rollback
//! ([`production::followup::ProductionFailedExecutor`]). Its routes are
//! handed to `oxy_api_custom_apps::routes`, which mounts them where they have
//! always been ([`console_routes`], [`runner_routes`]). And what the publish
//! and promote saga asks of it is the producer ([`queue`]), which sank into
//! `oxy-custom-apps`: a move queues the durable task this crate's executor
//! runs.
//!
//! **Whether a check holds a promote is the org's `promote_checks_gate`
//! flag** ([`settings`]). Off (phase 1), an attempt has four kinds and
//! nothing here changes promote. On, an attempt also has `smoke` and
//! `changes`, and the kinds an app requires (`apps.promotion_checks`) hold
//! its promote to production: `custom_apps_promote::checks_gate` reads these
//! rows and decides. On, production is checked too, after every move
//! ([`production`]).
//!
//! **Two environments** ([`environment`]). A *staging attempt* is what every
//! build that reaches staging gets. A *production attempt* is queued after
//! production's pointer moves to another build, with one kind,
//! `production_smoke`; a failure of it tells people and, where the app says
//! so, rolls production back. Every route that names an attempt names its
//! environment; absent, it is staging.
//!
//! **Producer.** Every move that makes staging serve a build queues ONE
//! durable task for it ([`queue::after_staging_move`]) with its `queued`
//! rows ([`task::BuildChecksTask::kinds`]): a publish to the channels or a
//! sandbox agent token's draft (`custom_apps_publish::pipeline`), a sandbox's
//! build promoted to staging and staging rolled back
//! (`custom_apps_promote::act`). Idempotent per
//! (environment, app, build, attempt); a staging move never fails for it.
//! [`queue::rerun`] queues the next attempt.
//!
//! **The task only starts a runner** ([`executor`] → [`dispatch`]): one GitHub
//! `workflow_dispatch`, then it ends. No check runs on the worker fleet.
//!
//! **The runner drives the checks** with one command, `oxyc checks run
//! <app-id> --build <row id> --attempt <n> --report`, on a GitHub Actions
//! runner signed in as the platform checker ([`runner`], [`admit`]):
//!
//! | Kind | Verdict computed by | How |
//! | --- | --- | --- |
//! | `validation` | the platform, from the bundle's recorded validation | written when the runner claims the attempt ([`validation`]) |
//! | `functions` | the platform, from its own function-run records | the build's `"check": true` functions are started at the claim and settled as the runner polls ([`functions`]) |
//! | `loads` | the runner: Playwright at desk 1440×900 and phone 390×844, waiting for `oxy-app-ready` | reported |
//! | `design_system` | the runner: the SDK floor, and the SDK's theme guard over the CSS [`design_system`] hands it | reported |
//! | `smoke`, `changes` | the runner (gate on only; `changes` is advisory) | reported |
//! | `production_smoke` | the runner, on production, against what production showed before the move (a production attempt's one kind) | reported |
//!
//! **Routes.** The console's, in the staff console nest ([`handlers`]): `GET
//! …/builds/{build}/checks`, `POST …/builds/{build}/checks/rerun`, `GET
//! …/checks/files/{name}` ([`files`]) and `POST …/checks/changes/seen`
//! ([`seen`]). The runner's five, outside that nest's layers ([`runner`]):
//! `POST …/checks/claim`, `POST …/checks/functions/settle`, `GET
//! …/checks/stylesheets`, `POST …/checks/report`, `PUT …/checks/files/{name}`.
//!
//! **An attempt nobody answers** is read off its rows ([`stalled`]): no runner
//! within ten minutes of being queued, or a runner whose latest claim left a
//! check open for thirty. Such an attempt reads `failed`, its open checks
//! `error`, and a rerun may start at once. **An attempt nothing was started
//! for** (a deployment with no runner configured) says so on its rows
//! (`stalled::NotStarted`) and is not one of those: its open checks read
//! `skipped` at once, saying how to run them by hand, and a rerun may always
//! start. An advisory row never stalls an attempt and is never left open
//! either: once nobody will write it, it is answered like the others, and an
//! attempt whose runner died with only `changes` left is closed by its next
//! reader and settles ([`settled::close_abandoned`]).
//!
//! **A skip nobody decided by judging the build is no pass**
//! ([`dto::not_checked`]): a check of an attempt nothing was started for,
//! and a check a claim closed because its environment no longer served the
//! build (`kind::Outcome::not_checked`). Both read `skipped`; neither
//! satisfies the gate, and their attempt never rolls up as `passed`.
//!
//! **What is kept.** In Postgres: statuses, a one-line summary and capped
//! findings, and the *names* of an attempt's files. The files themselves (a
//! screen's picture on staging and on production, their diff, a changed
//! screen's visible text, the CSS digest) are bytes in the build store,
//! beside the build and deleted with it ([`files`]); no trace or response
//! body is kept anywhere.
//!
//! **A settled attempt** is one whose every row that is not a model's has a
//! verdict. A staging attempt is handed on once when it settles ([`settled`]):
//! where the advisory notes start.
//!
//! **Advisory notes** ([`ai`]). A row carries `notes` beside its `detail`, and
//! a build one `summary` row. Where the gate is on, a settled staging attempt
//! queues one task that has the workspace's own model write them: a note on
//! each check that did not pass, a note on the changed screens, a
//! `design_audit` row and the summary. They inform and nothing else: no
//! status, state, gate or stall reads them.

// Every surface crate root declares it (`oxy-server`'s `recursion_limit_guard`):
// the handlers' futures exceed the default type-layout depth.
#![recursion_limit = "256"]

pub(crate) mod admit;
pub mod ai;
mod caller;
pub mod design_system;
pub mod dispatch;
pub mod environment;
pub mod error;
pub mod executor;
pub mod files;
pub mod functions;
pub mod handlers;
pub mod ports;
pub mod production;
pub mod requester;
pub mod runner;
pub mod seen;
pub mod settled;
pub mod task_queue;
pub mod validation;
// The vocabulary, the settings and the producer (the task, its rows, how they
// read, the moves that queue it) live in `oxy-custom-apps`, where the publish
// and promote saga queues a build's checks without naming this crate (domain
// CA3); re-exported so every `custom_apps_build_checks::<module>` path still
// resolves here.
pub use oxy_custom_apps::build_checks::{dto, kind, queue, settings, stalled, store, task};

pub use ai::BUILD_CHECKS_AI_KIND;
pub use production::PRODUCTION_FAILED_KIND;
pub use task::BUILD_CHECKS_KIND;

use std::sync::Arc;

use agentic_core::run_queue::RunQueue;
use agentic_core::task_queue::TaskQueue;
use axum::Router;
use axum::routing::{get, post};
use oxy_custom_apps_runtime::function_runs::CheckRuns;
use sea_orm::{DatabaseConnection, DatabaseTransaction};

use task_queue::OnQueue;

/// This surface's state (domain S1: concrete, applied inside the surface).
/// Every field required, every one handed in by `oxy-server`.
#[derive(Clone)]
pub struct BuildChecksState {
    /// The port the runner's claim starts the `functions` check through: the
    /// function runtime's adapter
    /// (`oxy_api_custom_apps_functions::custom_apps_functions::StagingCheckRuns`).
    pub runs: Arc<dyn CheckRuns>,
    /// The durable run queue a rerun queues the next attempt through
    /// (`runtime_host::run_queue()`).
    pub queue: Arc<dyn RunQueue<DatabaseTransaction>>,
    /// The task queue a settled attempt's advisory notes and a failed
    /// production check's follow-up are enqueued on, in their transaction
    /// (`runtime_host::task_queue()`, ac1f-5).
    pub task_queue: Arc<dyn TaskQueue<DatabaseTransaction>>,
    /// The same queue on a bare connection: what the `functions` check's
    /// settle reads the started runs' root tasks through
    /// (`agentic_runtime::run_store::DurableRunStore`, which takes the queue on
    /// a connection; `runtime_host::task_reads()`).
    pub task_reads: Arc<dyn TaskQueue<DatabaseConnection>>,
}

impl BuildChecksState {
    /// What queueing a build's checks goes through: the org's flags and
    /// [`Self::queue`].
    pub fn producer(&self) -> task::Producer<'_> {
        task::Producer {
            flags: oxy_feature_flags::port(),
            queue: self.queue.as_ref(),
        }
    }

    /// `db` and [`Self::task_queue`]: what a route that may enqueue a
    /// follow-up task writes through.
    pub fn on<'a>(&'a self, db: &'a DatabaseConnection) -> OnQueue<'a> {
        OnQueue {
            db,
            queue: self.task_queue.as_ref(),
        }
    }
}

/// The console's four routes, paths relative to `/api/customer-apps`: one
/// build's checks, their next attempt, a kept file and the seen mark.
/// `oxy-api-custom-apps` mounts them inside its staff console's guard stack
/// (`admin::apps::guarded`), where they have always been: Postgres reads, a
/// queued task and a build-store read, FleetOk with the nest. Each handler
/// also refuses a sandbox agent token, and answers not-found to a caller
/// without non-production reach (a publish token included): the rows are a
/// staging build's evidence. Over `state`: a rerun queues through it.
pub fn console_routes(state: BuildChecksState) -> Router {
    Router::new()
        .route("/{id}/builds/{build}/checks", get(handlers::show))
        .route("/{id}/builds/{build}/checks/rerun", post(handlers::rerun))
        // One file an attempt's runner kept (a screen's picture, a diff, a
        // changed screen's text): read from the build store, FleetOk with the
        // nest, the same door as the checks themselves. The checker uploads
        // them on its own route and cannot read one back here.
        .route("/{id}/builds/{build}/checks/files/{name}", get(files::get))
        // A person marks the screens a build changes as seen: one row write
        // and an audit row.
        .route("/{id}/builds/{build}/checks/changes/seen", post(seen::mark))
        .with_state(state)
}

/// The runner's five routes ([`runner`]), over `state`, paths relative to
/// `/api/customer-apps`. `oxy-api-custom-apps` mounts them in its nest after
/// the console's layers: their caller is the platform checker's service
/// token, which holds no console standing, so each handler decides for itself
/// through oxy-authz.
pub fn runner_routes(state: BuildChecksState) -> Router {
    runner::routes().with_state(state)
}
