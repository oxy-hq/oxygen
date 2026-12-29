//! A queued function run in a named app environment: how one is triggered,
//! and the rule that admits it there.
//!
//! **Outside production a queued run is admitted by what queued it**
//! ([`queued_admission`](super::queued_admission)): a manual run is a check —
//! a function its own build marks `"check": true` in `oxy-app.json`, the same
//! flag that lets a publish token run it in production
//! (`admin::apps::handlers::machine_may_run`); Run now `as=schedule` is a
//! function that declares a `schedule`; a cron fire also needs the
//! environment's schedules switch on; a webhook needs its `webhook` block.
//!
//! The rule is applied twice, on purpose. [`trigger`] refuses to *queue* a run
//! the build does not declare, so the caller hears `not_a_check` or
//! `not_scheduled` at once. [`admit_queued`] refuses to *run* one, reading the
//! declarations again from the build the worker actually resolved — the task
//! sat in a queue, and the environment's pointer may have moved to a build
//! where the function no longer declares what it was queued as.
//!
//! The trigger only writes a run and a task; it never runs the isolate.

use entity::prelude::AppFunctions;
use entity::{app_functions, apps};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use std::sync::Arc;

use agentic_core::task_queue::TaskQueue;
use sea_orm::{
    ColumnTrait, DatabaseConnection, DatabaseTransaction, EntityTrait, QueryFilter,
    TransactionTrait,
};
use uuid::Uuid;

use super::environment_gate::{self, Admission, Entrance, EnvironmentRefused};
use super::queued_admission::{
    self, Declared, EnvironmentState, QueuedRefusal, QueuedRefused, QueuedTrigger,
};
use super::{function_concurrency, function_task_policy, mail_task_policy};
use oxy_custom_apps::env_resolve::{ResolvedEnvironment, resolve_function_environment};
use oxy_custom_apps_runtime::function_trigger::FunctionJobTrigger;

/// Why a run was not queued, and what queued it: the port's vocabulary,
/// `oxy-custom-apps`' since custom-apps split B4.
pub(crate) use oxy_custom_apps_runtime::function_trigger::{Asked, TriggerError};

/// The variant name of a database or queue error, and nothing it carries.
///
/// An enqueue failure's text can quote the row it was writing: Postgres's jsonb
/// rejection puts a prefix of the task spec, which holds a webhook's body, in its
/// context. [`TriggerError::Enqueue`] is logged (to Sentry, for the webhook
/// receiver) and returned, so it keeps the kind (`Exec`, `ConnectionAcquire`)
/// and drops the detail.
fn error_kind(e: &dyn std::fmt::Debug) -> String {
    format!("{e:?}")
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect()
}

#[cfg(test)]
mod error_kind_tests {
    use super::*;

    #[test]
    fn an_enqueue_error_keeps_its_kind_and_not_the_payload() {
        let secret = "card 4242 4242 4242 4242";
        let e = sea_orm::DbErr::Exec(sea_orm::RuntimeErr::Internal(format!(
            "unsupported Unicode escape sequence; CONTEXT: JSON data, line 1: {{\"pan\": \"{secret}"
        )));
        let kind = error_kind(&e);
        assert_eq!(kind, "Exec");
        let shown = TriggerError::Enqueue(kind).to_string();
        assert!(
            !shown.contains("4242") && !shown.contains("JSON data"),
            "{shown}"
        );
        assert_eq!(shown, "failed to enqueue function job: Exec");
    }
}

/// Whether a function's manifest entry marks it as a check: the one reader
/// of the flag for a decision, `oxy-custom-apps`' since domain CA3 (the
/// promote checks read it too).
pub(crate) use oxy_custom_apps_runtime::function_runs::manifest_marks_check;

/// Why the runner refused a queued run: the trigger's rule
/// ([`queued_admission::decide`]), or the environment gate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum QueuedError {
    Refused(QueuedRefused),
    Gate(EnvironmentRefused),
}

impl QueuedError {
    /// The run's failure message.
    pub(crate) fn message(&self) -> String {
        match self {
            Self::Refused(refused) => refused.message(),
            Self::Gate(refused) => refused.message(),
        }
    }
}

/// A queued run's admission, by what queued it (`trigger`), what the function
/// declares in the build resolved here (`declared`), and the environment's
/// own state where the trigger's rule reads it
/// (`queued_admission::environment_state`).
///
/// A run admitted outside production takes the route entrance with reach
/// granted: a queued run has no viewer, and who may ask was decided when it
/// was queued (`admin::apps::environment_scope::resolve`, a webhook's
/// signature, a schedule row staff turned on). The gate still decides which
/// environments run functions at all, so an environment it refuses on a
/// route call is refused here too. Production takes `Entrance::Queued`, as it
/// always has.
///
/// Called by the runner, which only a node built with the isolate has.
pub(crate) fn admit_queued(
    resolved: &ResolvedEnvironment,
    trigger: QueuedTrigger,
    declared: Declared,
    state: Option<EnvironmentState>,
) -> Result<Admission, QueuedError> {
    queued_admission::decide(trigger, declared, resolved.is_production(), state).map_err(
        |why| {
            QueuedError::Refused(QueuedRefused {
                environment: resolved.environment.clone(),
                why,
            })
        },
    )?;
    let entrance = if resolved.is_production() {
        Entrance::Queued
    } else {
        Entrance::Route {
            non_production_reach: true,
        }
    };
    environment_gate::admit(resolved, entrance).map_err(QueuedError::Gate)
}

/// The function `name` in the build `environment` of `app` serves, as a job
/// queued by `trigger` may run it there: outside production a manual run is
/// a check and a webhook needs its block, and `as=schedule` needs a declared
/// schedule everywhere ([`queued_admission::decide`]).
async fn runnable_function(
    db: &DatabaseConnection,
    app: &apps::Model,
    environment: &AppEnvironment,
    name: &str,
    trigger: FunctionJobTrigger,
) -> Result<app_functions::Model, TriggerError> {
    let build_id = resolve_function_environment(db, app, environment)
        .await
        .map_err(|e| TriggerError::Db(format!("environment lookup failed: {e}")))?
        .build_id
        .ok_or_else(|| TriggerError::NoBuild(environment.clone()))?;
    // Validate the function exists in the build before enqueuing, so a typo is
    // an answer now rather than a failed run later.
    let function = AppFunctions::find()
        .filter(app_functions::Column::BuildId.eq(build_id))
        .filter(app_functions::Column::Name.eq(name))
        .one(db)
        .await
        .map_err(|e| TriggerError::Db(format!("app_functions lookup failed: {e}")))?
        .ok_or_else(|| TriggerError::FunctionNotFound(name.to_string()))?;
    let declared = Declared::of(function.manifest_json.as_ref());
    let production = *environment == AppEnvironment::Production;
    // The environment's switch and expiry are not asked here: no trigger a
    // request can queue reads them before the run (a webhook's route already
    // did), and the runner reads them again regardless.
    queued_admission::decide(trigger.queued(), declared, production, None)
        .map_err(|why| refused(why, name, environment))?;
    Ok(function)
}

/// The [`TriggerError`] a refusal of [`runnable_function`] answers.
fn refused(why: QueuedRefusal, function: &str, environment: &AppEnvironment) -> TriggerError {
    let (function, environment) = (function.to_string(), environment.clone());
    match why {
        QueuedRefusal::NotScheduled => TriggerError::NotScheduled {
            function,
            environment,
        },
        QueuedRefusal::NoWebhook => TriggerError::NoWebhook {
            function,
            environment,
        },
        QueuedRefusal::NoMail => TriggerError::NoMail {
            function,
            environment,
        },
        // A check is the rule for a manual run; the others need the
        // environment's state (or an event, a call, a task or a pipeline page,
        // which no request queues), which a request-time decision never reads.
        QueuedRefusal::NotACheck
        | QueuedRefusal::SchedulesOff
        | QueuedRefusal::EventsOff
        | QueuedRefusal::NoOn
        | QueuedRefusal::NotCallable
        | QueuedRefusal::NotATask
        | QueuedRefusal::PipelineOnly
        | QueuedRefusal::NotAPipelineSource
        | QueuedRefusal::UnknownTrigger
        | QueuedRefusal::Expired => TriggerError::NotACheck {
            function,
            environment,
        },
    }
}

/// How a queued run is recorded by the worker that runs it: its invocation
/// `mode`, and the sandbox agent token that queued it, when one did — which
/// stamps the invocation row and the run's held-write row.
#[derive(Clone, Copy, Debug)]
pub(crate) struct QueuedBy<'a> {
    pub mode: &'a str,
    /// What queued the run: the rule [`admit_queued`] applies to it.
    pub trigger: QueuedTrigger,
    pub credential_token_id: Option<Uuid>,
    /// `ctx.task`, for a task the app queued for its own function; `None`
    /// for every other run.
    pub task: Option<&'a oxy_custom_apps_runtime::function_ctx::CtxTask>,
}

/// Queue a one-off run of `function_name` of app `app_id`, as `asked`.
/// See [`QueuedFunctionRuns`], the entry point.
///
/// Production queues the task it always queued, naming no environment. Any
/// other environment's task names it, so the worker resolves that
/// environment's build and runs under its policy — and a worker that predates
/// the field's writers refuses the task rather than run it on production.
/// The task goes on `queue`, the kernel `TaskQueue` port oxy-server hands the
/// adapters below (ac1f-5).
pub(crate) async fn trigger(
    (db, queue): (&DatabaseConnection, &dyn TaskQueue<DatabaseTransaction>),
    app_id: Uuid,
    function_name: &str,
    input: Option<serde_json::Value>,
    asked: Asked<'_>,
) -> Result<String, TriggerError> {
    let seed = seed_for(db, (app_id, function_name), input, asked).await?;
    // The run row and its queue row commit together: a run committed alone is
    // "never started" to a booting server's cleanup, which fails it.
    let enqueue_err = |e: sea_orm::DbErr| TriggerError::Enqueue(error_kind(&e));
    let txn = db.begin().await.map_err(enqueue_err)?;
    let run_id = agentic_runtime::app_function_queue::enqueue_app_function_task(&txn, queue, seed)
        .await
        .map_err(|e| TriggerError::Enqueue(error_kind(&e)))?;
    txn.commit().await.map_err(enqueue_err)?;
    Ok(run_id)
}

/// What [`trigger_once`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Queued {
    /// This call queued a run; its id.
    Fresh(String),
    /// A live task of the same function, environment and key already held the
    /// key; nothing was written. Its run's id.
    Joined(String),
}

impl Queued {
    pub(crate) fn run_id(&self) -> &str {
        match self {
            Self::Fresh(id) | Self::Joined(id) => id,
        }
    }
}

/// [`trigger`], unless a live task of the same function and environment
/// already holds `key`: then that task's run is named and nothing is written.
/// The inbound-mail intake keys on the mail id, so a message the receiving
/// service delivers twice starts one run.
pub(crate) async fn trigger_once(
    (db, queue): (&DatabaseConnection, &dyn TaskQueue<DatabaseTransaction>),
    target: (Uuid, &str),
    input: serde_json::Value,
    (asked, key): (Asked<'_>, &str),
) -> Result<Queued, TriggerError> {
    let seed = seed_for(db, target, Some(input), asked).await?;
    let seeded = agentic_runtime::app_function_queue::enqueue_app_function_task_once(
        db, queue, seed, None, key,
    )
    .await
    .map_err(|e| TriggerError::Enqueue(error_kind(&e)))?;
    match seeded {
        agentic_runtime::app_function_queue::SeededOnce::Queued(id) => Ok(Queued::Fresh(id)),
        agentic_runtime::app_function_queue::SeededOnce::Joined(id) => Ok(Queued::Joined(id)),
        // No cap is passed, so the queue never answers Full.
        agentic_runtime::app_function_queue::SeededOnce::Full(_) => {
            Err(TriggerError::Enqueue("Full".to_string()))
        }
    }
}

/// The seed of one function run: admitted against the build `asked`'s
/// environment serves, and carrying the task's trigger, input and credential.
async fn seed_for(
    db: &DatabaseConnection,
    (app_id, function_name): (Uuid, &str),
    input: Option<serde_json::Value>,
    asked: Asked<'_>,
) -> Result<agentic_runtime::app_function_queue::AppFunctionSeed, TriggerError> {
    let environment = asked.environment;
    let app = apps::Entity::find_by_id(app_id)
        .one(db)
        .await
        .map_err(|e| TriggerError::Db(format!("app lookup failed: {e}")))?
        .ok_or(TriggerError::AppNotFound)?;
    let function = runnable_function(db, &app, environment, function_name, asked.trigger).await?;
    let manifest = function.manifest_json.as_ref();
    let policy = manifest.and_then(match asked.trigger {
        FunctionJobTrigger::Mail => mail_task_policy,
        _ => function_task_policy,
    });
    let concurrency = manifest.and_then(function_concurrency);
    let mut task =
        agentic_runtime::app_function_task::AppFunctionTask::new(app_id.to_string(), function_name);
    task.trigger = Some(asked.trigger.as_str().to_string());
    task.input = input.filter(|v| !v.is_null());
    task.traceparent = oxy_telemetry::propagation::current_traceparent();
    task.environment = (*environment != AppEnvironment::Production).then(|| environment.name());
    task.credential_token_id = asked.credential_token_id.map(|id| id.to_string());
    Ok(agentic_runtime::app_function_queue::AppFunctionSeed {
        workspace_id: app.project_id,
        policy,
        task,
        concurrency,
    })
}

/// The [`FunctionRuns`](oxy_custom_apps_runtime::function_runs::FunctionRuns) port's
/// one adapter (custom-apps split B4): [`trigger`], for the callers outside
/// the function runtime that queue a run (a webhook delivery, the console's
/// Run now). Wired by `oxy-server` into the surface's state.
///
/// **Any function in the build can be queued this way, a route-only one
/// included.** It runs on the background/system path a scheduled fire uses:
/// the org-owner identity and whatever `input` the caller gave as the request
/// body, empty when none. A function written to require a request body or
/// caller will see an empty body, so author functions meant to run as jobs to
/// read from `ctx`/secrets instead.
pub struct QueuedFunctionRuns {
    /// The task queue a run goes on (oxy-server's `runtime_host::task_queue`).
    pub queue: Arc<dyn TaskQueue<DatabaseTransaction>>,
}

#[async_trait::async_trait]
impl oxy_custom_apps_runtime::function_runs::FunctionRuns for QueuedFunctionRuns {
    async fn queue(
        &self,
        db: &DatabaseConnection,
        (app_id, name): (Uuid, &str),
        input: Option<serde_json::Value>,
        asked: Asked<'_>,
    ) -> Result<String, TriggerError> {
        trigger((db, self.queue.as_ref()), app_id, name, input, asked).await
    }
}

/// The promote checks' [`CheckRuns`](oxy_custom_apps_runtime::function_runs::CheckRuns)
/// adapter (domain CA3): their `functions` check starts each of a build's
/// `"check": true` functions on staging through [`trigger`], as a person's
/// manual run would be queued there, so it is admitted by the same rule. Wired
/// by `oxy-server` into the build-checks piece's runner routes.
pub struct StagingCheckRuns {
    /// The task queue a run goes on (oxy-server's `runtime_host::task_queue`).
    pub queue: Arc<dyn TaskQueue<DatabaseTransaction>>,
}

#[async_trait::async_trait]
impl oxy_custom_apps_runtime::function_runs::CheckRuns for StagingCheckRuns {
    async fn queue_on_staging(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        name: &str,
    ) -> Result<String, String> {
        let asked = Asked {
            trigger: FunctionJobTrigger::Manual,
            environment: &AppEnvironment::Staging,
            credential_token_id: None,
        };
        trigger((db, self.queue.as_ref()), app_id, name, None, asked)
            .await
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
#[path = "check_run_tests.rs"]
mod tests;
