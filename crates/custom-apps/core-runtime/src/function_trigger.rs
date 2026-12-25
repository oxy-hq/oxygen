//! Why a one-off custom-app function job was queued, and the trigger the
//! runner reads back from the task's label.
//!
//! Two closed enums, moved out of `oxy-app` unchanged (domain-boundaries S6
//! step 3). [`FunctionJobTrigger`] is what a caller states when it queues a job;
//! [`QueuedTrigger`] is what the runner reads back from the label. They stay
//! together because [`FunctionJobTrigger::queued`] maps one to the other.
//!
//! Beside them, what a caller says and hears when it asks the function runtime
//! to queue one (custom-apps split B4): [`Asked`] and [`TriggerError`], the
//! vocabulary of the [`FunctionRuns`](crate::function_runs::FunctionRuns)
//! port, and [`WebhookContract`] and [`MailContract`], what a function's
//! `webhook` and `mail` blocks resolve to for the routes that admit a delivery
//! before queueing it. And
//! [`declared_schedule`], the cron a function's manifest declares, which the
//! queued admission and the environment schedules both read (custom-apps split
//! C6-prep).

use oxy_shared::custom_app_environment::AppEnvironment;
use uuid::Uuid;

/// The cron a function's manifest declares, if any — the same reading the
/// schedule rows are registered from.
pub fn declared_schedule(manifest: &serde_json::Value) -> Option<&str> {
    manifest.get("schedule").and_then(serde_json::Value::as_str)
}

/// Why a one-off function job was enqueued.
///
/// An enum rather than a `&str` because the label is not free text: it is
/// replayed by `app_function_executor` as the invocation `mode`, and any value
/// that executor does not recognise silently becomes `schedule` — a function
/// branching on `mode` would then be told a webhook was a cron fire. Making the
/// set closed here means a new trigger cannot be added without visiting that
/// match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionJobTrigger {
    /// Admin console **Run now**, or the API job trigger.
    Manual,
    /// A verified inbound webhook from a third party.
    Webhook,
    /// **Run now** `as=schedule`: a scheduled function run once as its
    /// schedule would run it — no input, the system identity, its retry
    /// policy (environments design §4.5, ruling 3). Its invocation `mode` is
    /// `manual`: a person asked.
    ScheduleNow,
    /// An event another app published, delivered to a function that declares
    /// it listens (`on`) in its manifest. Its invocation `mode` is `event`.
    Event,
    /// A task the app queued for one of its own functions (`ctx.tasks.enqueue`,
    /// app function tasks design §2): a wake-up, run as the system, in the
    /// queuing run's environment, for a function that declares `"task": true`.
    /// Its invocation `mode` is `task`.
    Task,
    /// An inbound email addressed to the app, handed to the function that
    /// declares `mail` (`mail_in`, `internal-docs/2026-12-11-document-intake-design.md`
    /// §5.3): run as the system, its input the message's parts as storage keys.
    /// Its invocation `mode` is `mail`.
    Mail,
}

impl FunctionJobTrigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Webhook => "webhook",
            Self::ScheduleNow => "schedule_now",
            Self::Event => "event",
            Self::Task => "task",
            Self::Mail => "mail",
        }
    }

    /// The trigger the runner reads back from the task's label.
    pub fn queued(self) -> QueuedTrigger {
        match self {
            Self::Manual => QueuedTrigger::Manual,
            Self::Webhook => QueuedTrigger::Webhook,
            Self::ScheduleNow => QueuedTrigger::ScheduleNow,
            Self::Event => QueuedTrigger::Event,
            Self::Task => QueuedTrigger::Task,
            Self::Mail => QueuedTrigger::Mail,
        }
    }
}

/// What queued a run, as its task's trigger label says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueuedTrigger {
    /// A cron fire (`scheduled`), and every task queued before the label was
    /// carried, which were all cron fires.
    Cron,
    /// Run now, or a check run (`manual`).
    Manual,
    /// Run now as the function's schedule would run it (`schedule_now`).
    ScheduleNow,
    /// A verified inbound webhook (`webhook`).
    Webhook,
    /// A published event delivered to a listening function (`event`).
    Event,
    /// Another app's `ctx.apps.call`, or a `ctx.apps.send` delivered (`call`).
    Call,
    /// A task the app queued for its own function (`task`).
    Task,
    /// An inbound email delivered to the function that declares `mail` (`mail`).
    Mail,
    /// A page of an Airconductor pipeline, pulled from the function that is
    /// the pipeline's source (`pipeline`; pipelines design §3.2). Only the
    /// pipeline's page executor invokes a source, so the queued function path
    /// refuses this label (`queued_admission::decide`). Known one release
    /// before anything writes it, as `task` was.
    Pipeline,
    /// A label this release does not know: queued by a newer one. Never run
    /// (`app_function_executor::read_task` refuses it) — an unknown label used
    /// to read as a cron fire, which ran a function under rules it was not
    /// queued for.
    Unknown,
}

impl QueuedTrigger {
    /// The trigger a task's label names. No label (a task queued before the
    /// field was carried) and `scheduled` are cron fires; a label this release
    /// does not know is [`Self::Unknown`], which fails closed.
    pub fn from_label(label: Option<&str>) -> Self {
        match label {
            Some("manual") => Self::Manual,
            Some("schedule_now") => Self::ScheduleNow,
            Some("webhook") => Self::Webhook,
            Some("event") => Self::Event,
            Some("call") => Self::Call,
            Some("task") => Self::Task,
            Some("mail") => Self::Mail,
            Some("pipeline") => Self::Pipeline,
            None | Some("scheduled") => Self::Cron,
            Some(_) => Self::Unknown,
        }
    }
}

/// What queued a run, where it runs, and the token that asked for it.
#[derive(Clone, Copy, Debug)]
pub struct Asked<'a> {
    pub trigger: FunctionJobTrigger,
    pub environment: &'a AppEnvironment,
    /// The sandbox agent token that asked, when one did. It rides the task,
    /// and the worker admits it again before the run starts
    /// (`app_function_agent::recheck`): a run queued by a token that has
    /// since been revoked, or whose minter lost reach, is cancelled.
    pub credential_token_id: Option<Uuid>,
}

/// Why a run was not queued.
#[derive(Debug, thiserror::Error)]
pub enum TriggerError {
    #[error("app not found")]
    AppNotFound,
    #[error("the {0} environment of this app has no build")]
    NoBuild(AppEnvironment),
    #[error("function '{0}' not found in the build the environment serves")]
    FunctionNotFound(String),
    #[error(
        "function '{function}' is not marked `\"check\": true` in the build the {environment} \
         environment serves; outside production only a check runs as a job"
    )]
    NotACheck {
        function: String,
        environment: AppEnvironment,
    },
    #[error(
        "function '{function}' declares no `schedule` in the build the {environment} environment \
         serves, so it cannot run as a schedule"
    )]
    NotScheduled {
        function: String,
        environment: AppEnvironment,
    },
    #[error(
        "function '{function}' declares no `webhook` block in the build the {environment} \
         environment serves"
    )]
    NoWebhook {
        function: String,
        environment: AppEnvironment,
    },
    #[error(
        "function '{function}' declares no `mail` block in the build the {environment} \
         environment serves"
    )]
    NoMail {
        function: String,
        environment: AppEnvironment,
    },
    /// Holds only the error's kind, never its text: an enqueue failure's text
    /// can quote the row it was writing, a webhook's body included
    /// (`oxy-api-custom-apps`' `check_run::error_kind`).
    #[error("failed to enqueue function job: {0}")]
    Enqueue(String),
    #[error("{0}")]
    Db(String),
}

/// A function's declared webhook contract, resolved: every field the route
/// needs to verify a delivery, defaults applied. Read from a function's
/// manifest by the function runtime (`function_webhook_contract`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookContract {
    /// The app secret holding the signing key(s), comma-separated for rotation.
    pub secret_var: String,
    /// The header carrying the signature.
    pub signature_header: String,
    /// `hex` or `base64`.
    pub encoding: String,
    /// A provider prefix before the digest (`sha256=`), or none.
    pub signature_prefix: Option<String>,
}

/// A function's declared mail contract, resolved: who may send to it besides the
/// org's members. Read from a function's manifest by the function runtime
/// (`function_mail_contract`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MailContract {
    /// `mail.allowFrom`, lower-case: each an exact address or `*@domain`. Empty
    /// when the block declares none, so only an org member's mail is taken.
    pub allow_from: Vec<String>,
}

/// The FaaS semconv trigger for an invocation `mode`.
pub fn faas_trigger(mode: &str) -> &'static str {
    match mode {
        "route" => "http",
        "schedule" => "timer",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_trigger_round_trips_its_label() {
        assert_eq!(FunctionJobTrigger::Event.as_str(), "event");
        assert_eq!(FunctionJobTrigger::Event.queued(), QueuedTrigger::Event);
        assert_eq!(FunctionJobTrigger::Task.as_str(), "task");
        assert_eq!(FunctionJobTrigger::Task.queued(), QueuedTrigger::Task);
        assert_eq!(
            QueuedTrigger::from_label(Some("event")),
            QueuedTrigger::Event
        );
    }

    #[test]
    fn mail_trigger_round_trips_its_label() {
        assert_eq!(FunctionJobTrigger::Mail.as_str(), "mail");
        assert_eq!(FunctionJobTrigger::Mail.queued(), QueuedTrigger::Mail);
        assert_eq!(QueuedTrigger::from_label(Some("mail")), QueuedTrigger::Mail);
    }

    /// `pipeline` is known, and has no [`FunctionJobTrigger`]: no caller
    /// queues a source function through the function runtime.
    #[test]
    fn pipeline_is_a_known_label() {
        assert_eq!(
            QueuedTrigger::from_label(Some("pipeline")),
            QueuedTrigger::Pipeline
        );
        for label in ["Pipeline", "pipeline_page", "pipelines"] {
            assert_eq!(
                QueuedTrigger::from_label(Some(label)),
                QueuedTrigger::Unknown,
                "{label:?}"
            );
        }
    }

    #[test]
    fn call_is_known_and_a_label_nobody_knows_fails_closed() {
        assert_eq!(QueuedTrigger::from_label(Some("call")), QueuedTrigger::Call);
        assert_eq!(QueuedTrigger::from_label(Some("task")), QueuedTrigger::Task);
        assert_eq!(QueuedTrigger::from_label(None), QueuedTrigger::Cron);
        assert_eq!(
            QueuedTrigger::from_label(Some("scheduled")),
            QueuedTrigger::Cron
        );
        for label in ["send", "backfill", "Manual", ""] {
            assert_eq!(
                QueuedTrigger::from_label(Some(label)),
                QueuedTrigger::Unknown,
                "{label:?}"
            );
        }
    }

    #[test]
    fn faas_trigger_follows_the_invocation_mode() {
        assert_eq!(faas_trigger("route"), "http");
        assert_eq!(faas_trigger("schedule"), "timer");
        assert_eq!(faas_trigger("manual"), "other");
        assert_eq!(faas_trigger("airway"), "other");
    }
}
