//! Running another app's function for `ctx.apps.call` (`host/apps_op.rs`).
//!
//! A call runs the callee exactly as a queued run does: the callee's build in
//! the caller's environment, its own `ctx.env` secrets, capabilities and OLTP
//! schema, in a
//! fresh isolate from the warm pool on its own thread. What differs is that it
//! is in process, not queued; that it is admitted by the callee's `callable`
//! mark (`queued_admission`, trigger `call`); that its timeout is the smallest
//! of what the caller asked, the callee function's own and what the caller has
//! left; and that its invocation row has mode `call` and names the caller's
//! invocation as its parent. It runs as the chain's person when there is one
//! (their credential's ceiling included, after `Action::AppCall` allowed it
//! at the host), else as the system. Its output never enters Oxy's Postgres.
//!
//! Files that come with the call (`{ files }`) are copied into the callee's
//! storage once it is admitted and prepared, out of the call's own budget
//! (`handoff`), and the callee finds them in `ctx.caller.files`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use entity::apps;
use oxy_custom_apps::calls::{CallErrorKind, callee_budget};
use oxy_custom_apps_runtime::app_calls::{
    AppCall, AppCallReport, AppCalls, ChainPlace, HandedOver, NamedFiles, SentFiles,
};
use oxy_custom_apps_runtime::function_host_factory::Person;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use super::call_limits::{self, ChainBudget, ChainRefusal, NestedRefusal};
use super::handoff::{Callee, Copies, Order};
use super::pipeline::{self, PrepareError};
use super::queued_admission::{QueuedRefusal, QueuedTrigger};
use super::run_hosts::Hosts;
use super::{QueuedBy, QueuedReport, QueuedRun};

/// Where a call puts the callee in its chain: the callee's position (its
/// caller's next depth), the chain's root and the person behind it.
#[derive(Debug, Clone)]
pub(crate) struct ChainStart {
    pub position: i32,
    pub root: Uuid,
    pub actor: Option<String>,
    pub budget: Arc<ChainBudget>,
    /// The (app, function) pairs above the callee on its synchronous chain,
    /// its caller last: what a cycle is detected against.
    pub path: Vec<(String, String)>,
}

/// One call, from the caller's side.
#[derive(Debug, Clone)]
pub(crate) struct CallRun {
    /// What the callee's `ctx.caller` reports.
    pub caller: oxy_custom_apps_runtime::function_ctx::CtxCaller,
    /// The files the call names, copied for the callee before it runs.
    pub files: Option<NamedFiles>,
    /// The callee's depth: its caller's next depth.
    pub position: i32,
    /// The first event or invocation of the chain.
    pub root: Uuid,
    /// `timeoutMs`, when the caller gave one.
    pub asked: Option<Duration>,
    /// What the caller has left of its own budget.
    pub remaining: Duration,
    /// The calling invocation: the callee's `parent_invocation_id`.
    pub parent: Uuid,
    /// The person the chain runs for, when one is: the callee runs as them.
    /// `None` runs it as the system.
    pub person: Option<Person>,
    /// The chain's shared budget, which the callee's own calls draw on too.
    pub chain_budget: Arc<ChainBudget>,
    /// The synchronous chain down to and including the caller.
    pub path: Vec<(String, String)>,
    /// What the callee may spend ([`callee_budget`]); set once the callee's own
    /// timeout is known.
    pub budget: Duration,
}

impl CallRun {
    pub(super) fn chain(&self) -> ChainStart {
        ChainStart {
            position: self.position,
            root: self.root,
            actor: self.caller.actor.clone(),
            budget: self.chain_budget.clone(),
            path: self.path.clone(),
        }
    }
}

impl ChainStart {
    /// The callee's place in its chain, as its host keeps it.
    pub(super) fn place(&self) -> ChainPlace {
        ChainPlace {
            position: self.position,
            root: self.root,
            actor: self.actor.clone(),
            path: self.path.clone(),
        }
    }
}

/// A call that did not return the callee's answer, before the callee ran or
/// while it did not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CallFailure {
    pub kind: CallErrorKind,
    pub message: String,
}

impl CallFailure {
    pub(super) fn of(kind: CallErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

/// The failure a refusal to run the callee is, for the caller.
fn failure_of(e: PrepareError, app: &apps::Model, function: &str) -> CallFailure {
    let target = format!("{}/{function}", app.slug);
    match e {
        PrepareError::NoBuild(environment) => CallFailure::of(
            CallErrorKind::NotDeployed,
            format!("{} has no build in the {environment} environment", app.slug),
        ),
        PrepareError::FunctionNotFound { .. } => CallFailure::of(
            CallErrorKind::NotFound,
            format!("{target}: no such function in the live build"),
        ),
        PrepareError::QueuedRefused(refused) => {
            let kind = match refused.why {
                QueuedRefusal::NotCallable => CallErrorKind::NotCallable,
                QueuedRefusal::Expired => CallErrorKind::NotDeployed,
                _ => CallErrorKind::Refused,
            };
            CallFailure::of(kind, format!("{target}: {}", refused.message()))
        }
        PrepareError::Refused(refused) => CallFailure::of(
            CallErrorKind::Refused,
            format!("{target}: {}", refused.message()),
        ),
        other => CallFailure::of(
            CallErrorKind::Failed,
            format!("{target}: {}", other.into_message(function)),
        ),
    }
}

/// Run `function` of `app` in `environment` for `call`, with `input` as the
/// request body, and report how it ended. `cancel` ends the callee; it is the
/// caller's own, so a caller that stops takes its calls with it.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_call(
    db: &DatabaseConnection,
    app: &apps::Model,
    environment: &AppEnvironment,
    function: &str,
    mut call: CallRun,
    input: Vec<u8>,
    cancel: tokio_util::sync::CancellationToken,
    // What the callee's host is built through: the caller's.
    hosts: Hosts,
) -> Result<QueuedReport, CallFailure> {
    let door = pipeline::Door::Queued {
        trigger: QueuedTrigger::Call,
    };
    let admitted = pipeline::admit(db, app, environment, function, door)
        .await
        .map_err(|e| failure_of(e, app, function))?;
    // The callee runs as the chain's person, so its route gate is asked here too.
    if let Some(why) =
        super::access_gate::person_run_refusal(&admitted, call.person.is_some(), function)
    {
        return Err(CallFailure::of(CallErrorKind::Refused, why));
    }
    let own = super::resolve_timeout(&admitted.manifest);
    let admitted_at = Instant::now();
    call.budget = budget_after(&call, own, Duration::ZERO)?;
    let admission = admitted.admission.clone();
    let prepared = pipeline::prepare(
        (db, &hosts.env_homes),
        app,
        admission,
        admitted.build(),
        function,
    )
    .await
    .map_err(|e| failure_of(e, app, function))?;
    let owner_id = oxy_custom_apps::org_owner::org_owner(db, app.org_id)
        .await
        .map_err(|e| CallFailure::of(CallErrorKind::Failed, e))?;
    // The last step before the callee's row: a call refused by anything above
    // copied nothing.
    let callee = Callee {
        db,
        app,
        environment,
        function,
        manifest: &admitted.manifest,
        build_manifest: prepared.build.manifest_json.as_ref(),
    };
    let handed = take_files(&callee, &mut call, (own, admitted_at), &cancel).await?;
    let queued = QueuedBy {
        mode: "call",
        trigger: QueuedTrigger::Call,
        credential_token_id: None,
        task: None,
    };
    let invocation_id = super::insert_queued_invocation(
        db,
        app,
        &admitted,
        function,
        &queued,
        super::QueuedFor {
            parent: Some(call.parent),
            user_id: call.person.as_ref().map(|p| p.user_id),
        },
    )
    .await;
    let run = QueuedRun {
        db,
        app,
        admitted: &admitted,
        function_name: function,
        queued: &queued,
        owner_id,
        invocation_id,
        cancel,
        hosts,
        event_run: None,
        call: Some(call),
    };
    let report = super::run_queued(run, prepared, input, None).await;
    super::handoff::after_run(&report.status, handed).await;
    Ok(report)
}

/// What the callee may spend ([`callee_budget`]) once `spent` has gone from
/// what the call asked for and what its caller has.
fn budget_after(call: &CallRun, own: Duration, spent: Duration) -> Result<Duration, CallFailure> {
    let asked = call.asked.map(|asked| asked.saturating_sub(spent));
    callee_budget(asked, own, call.remaining.saturating_sub(spent)).ok_or_else(|| {
        CallFailure::of(
            CallErrorKind::Timeout,
            "the caller has no time left to wait for an answer",
        )
    })
}

/// Copy the call's files, when it names any, and tell the callee of them in
/// `call.caller`; their keys. The time it took since `admitted_at` is the
/// call's, whose `budget` is what is left of it.
async fn take_files(
    callee: &Callee<'_>,
    call: &mut CallRun,
    (own, admitted_at): (Duration, Instant),
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<Vec<String>, CallFailure> {
    let Some(files) = call.files.take() else {
        return Ok(Vec::new());
    };
    let copies = hand_over_within(callee, files, call, cancel).await?;
    // With no time left the copies are dropped here, and so deleted.
    call.budget = budget_after(call, own, admitted_at.elapsed())?;
    call.caller.files = copies.keep();
    Ok(call.caller.files.iter().map(|f| f.key.clone()).collect())
}

/// Copy the call's `files` to the callee within the call's budget, and only
/// while its caller still waits.
async fn hand_over_within(
    callee: &Callee<'_>,
    files: NamedFiles,
    call: &CallRun,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<Copies, CallFailure> {
    let order = Order {
        files,
        sender: call.caller.app.clone(),
        id: Uuid::new_v4(),
        repeats: false,
    };
    let timeout = |text: &str| Err(CallFailure::of(CallErrorKind::Timeout, text));
    tokio::select! {
        copies = super::handoff::hand_over(callee, order) => copies,
        () = tokio::time::sleep(call.budget) => {
            timeout("the files were not copied in the time the call has")
        }
        () = cancel.cancelled() => timeout("the caller stopped while its files were copied"),
    }
}

/// One run's [`AppCalls`]: what every call the run makes shares, so the host
/// hands it only the call. Built where the run is (`run_with_runtime_inner`).
pub(crate) struct RunAppCalls {
    pub db: DatabaseConnection,
    /// The run's environment: the callee runs in it.
    pub environment: AppEnvironment,
    pub org_id: Uuid,
    /// The person the run is for: a call runs as them, once they may open the
    /// target app. `None` runs it as the system.
    pub person: Option<Person>,
    /// The chain of calls this run is in: shared with its callees.
    pub chain: Arc<ChainBudget>,
    /// Whether this run is itself a callee (it holds a nested permit).
    pub callee: bool,
    /// What the callee's host is built through: the caller's.
    pub hosts: Hosts,
}

#[async_trait::async_trait]
impl AppCalls for RunAppCalls {
    async fn call(&self, call: AppCall) -> Result<AppCallReport, String> {
        self.authorize(&call.app).await?;
        let (_slot, _permit) = self.callee_capacity(call.deadline).await?;
        let input = serde_json::to_vec(&call.body)
            .map_err(|e| CallErrorKind::Refused.message(e.to_string()))?;
        let run = CallRun {
            caller: call.caller,
            files: call.files,
            position: call.position,
            root: call.root,
            asked: call.asked,
            remaining: remaining(call.deadline),
            parent: call.parent,
            person: self.person.clone(),
            chain_budget: self.chain.clone(),
            path: call.path,
            budget: Duration::ZERO,
        };
        let reported = run_call(
            &self.db,
            &call.app,
            &self.environment,
            &call.function,
            run,
            input,
            call.cancel,
            self.hosts.clone(),
        )
        .await
        .map_err(|f| f.kind.message(f.message))?;
        Ok(AppCallReport {
            status: reported.status,
            http_status: reported.http_status,
            body: reported.body,
            error: reported.error,
        })
    }

    /// May the person this run is for open `app` in this run's environment?
    /// The one question a call asks, at the target's door
    /// ([`may_call_as`](super::app_call_access::may_call_as)). A run with no
    /// person (a schedule, an event, a send delivered as the system) is the
    /// system and is not asked; it carries no more than a background run has.
    async fn authorize(&self, app: &apps::Model) -> Result<(), String> {
        let Some(person) = &self.person else {
            return Ok(());
        };
        let environment = &self.environment;
        if super::app_call_access::may_call_as(
            &self.db,
            &oxy_access::Caller::from(person.caller.clone()),
            app,
            environment,
            "custom_app_call",
        )
        .await
        {
            Ok(())
        } else {
            Err(CallErrorKind::Refused.message(format!(
                "the person this call runs for may not open `{}` in {environment}",
                app.slug
            )))
        }
    }

    async fn hand_over(&self, send: SentFiles) -> Result<HandedOver, String> {
        let for_a_person = self.person.is_some();
        super::handoff::hand_over_send(&self.db, &self.environment, for_a_person, send)
            .await
            .map_err(|f| f.kind.message(f.message))
    }
}

impl RunAppCalls {
    /// The capacity one callee of this run needs: a slot in the chain and a
    /// nested permit, both held until the callee ends. A root caller waits for
    /// them up to what it has left; a callee that calls on never waits.
    async fn callee_capacity(
        &self,
        deadline: Option<Instant>,
    ) -> Result<(call_limits::ChainSlot, call_limits::NestedPermit), String> {
        let busy = |text: &str| CallErrorKind::Busy.message(text);
        let wait = remaining(deadline).saturating_sub(oxy_custom_apps::calls::BUDGET_MARGIN);
        let give_up = Instant::now() + if self.callee { Duration::ZERO } else { wait };
        let slot = loop {
            match self.chain.try_slot() {
                Ok(slot) => break slot,
                Err(ChainRefusal::Total) => {
                    return Err(busy("this chain of calls has made its 32 calls"));
                }
                Err(ChainRefusal::InFlight) if Instant::now() >= give_up => {
                    return Err(busy(
                        "this chain of calls has its callees in flight already",
                    ));
                }
                Err(ChainRefusal::InFlight) => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        };
        let left = give_up.saturating_duration_since(Instant::now());
        let permit = if self.callee {
            call_limits::try_nested(self.org_id)
        } else {
            call_limits::wait_nested(self.org_id, left).await
        };
        let permit = permit.map_err(|why| {
            busy(match why {
                NestedRefusal::Org => "this org has all its nested function isolates running",
                NestedRefusal::Global => "this server has all its nested function isolates running",
            })
        })?;
        Ok((slot, permit))
    }
}

/// What is left of a run's budget, from its deadline (`None`: no deadline).
fn remaining(deadline: Option<Instant>) -> Duration {
    deadline.map_or(Duration::from_secs(300), |d| {
        d.saturating_duration_since(Instant::now())
    })
}
