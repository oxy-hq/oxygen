//! The intake: a delivery in, an outcome out (§4).
//!
//! 1. resolve the app and environment; unknown is `NoSuchAddress`;
//! 2. the pauses, in the webhook's order: the org switch, the app's, the
//!    function's: `Paused`, so the sender keeps the message and retries;
//! 3. parse, or `Unreadable`;
//! 4. the sender policy ([`policy::decide`]), over the manifest's `allowFrom`
//!    and the senders a person added, then the hourly [`limits`]: drop, hold,
//!    or deliver;
//! 5. a held message goes outside the app's silo, nothing queued;
//! 6. a delivered one is stored in the silo and queued once per mail id, and
//!    leaves a receipt. A message with a receipt stops at step 1: `Duplicate`.
//!
//! A person's release runs step 6 on a held message, with no policy. What became
//! of each message is said in the console's [`log`].

use std::sync::Arc;

use agentic_core::task_queue::TaskQueue;
use async_trait::async_trait;
use oxy_custom_apps::storage::mail_log::LogState;
use oxy_custom_apps::storage::{RetentionPolicy, held_mail, mail_receipts, mail_senders};
use oxy_custom_apps_runtime::function_trigger::{Asked, FunctionJobTrigger, TriggerError};
use oxy_custom_apps_runtime::mail_intake::{
    DropReason, HeldMail, HoldReason, MailError, MailIntake, MailOutcome, MailRequest, Verdict,
    Verdicts,
};
use oxy_custom_apps_runtime::mail_record::{MailFile, OpenedMail};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{DatabaseConnection, DatabaseTransaction};
use uuid::Uuid;

use super::input::{self, MailInput};
use super::parse::{self, ParsedMail};
use super::policy::{self, Decision, Sender};
use super::resolve::{self, Resolved};
use super::store::{self, MAX_PART_BYTES, StoreError};
use super::{audit, limits, log, metrics, open};
use crate::custom_apps_functions::check_run;
use crate::webhooks::{refuse_while_function_paused, refuse_while_paused};

/// The [`MailIntake`] port's one adapter: queues the run through the same
/// task queue every function run goes on. Wired by `oxy-server`.
pub struct QueuedMailIntake {
    /// The task queue a run goes on (oxy-server's `runtime_host::task_queue`).
    pub queue: Arc<dyn TaskQueue<DatabaseTransaction>>,
}

#[async_trait]
impl MailIntake for QueuedMailIntake {
    async fn receive(
        &self,
        db: &DatabaseConnection,
        request: MailRequest<'_>,
    ) -> Result<MailOutcome, MailError> {
        let env = Env {
            db,
            queue: self.queue.as_ref(),
        };
        receive(&env, request).await
    }

    async fn release(
        &self,
        db: &DatabaseConnection,
        (app_id, environment): (Uuid, &AppEnvironment),
        id: &str,
        released_by: Uuid,
    ) -> Result<MailOutcome, MailError> {
        let env = Env {
            db,
            queue: self.queue.as_ref(),
        };
        release(&env, (app_id, environment), id, released_by).await
    }

    async fn open(
        &self,
        target: (Uuid, &AppEnvironment),
        id: &str,
    ) -> Result<Option<OpenedMail>, MailError> {
        open::open(target, id).await
    }

    async fn attachment(
        &self,
        target: (Uuid, &AppEnvironment),
        id: &str,
        n: usize,
    ) -> Result<MailFile, MailError> {
        open::attachment(target, id, n).await
    }

    async fn run_again(
        &self,
        db: &DatabaseConnection,
        target: (Uuid, &AppEnvironment),
        id: &str,
    ) -> Result<MailOutcome, MailError> {
        let env = Env {
            db,
            queue: self.queue.as_ref(),
        };
        run_again(&env, target, id).await
    }
}

struct Env<'a> {
    db: &'a DatabaseConnection,
    queue: &'a dyn TaskQueue<DatabaseTransaction>,
}

/// One message on its way to a function: everything step 6 and a hold need.
pub(super) struct Delivery<'a> {
    pub target: &'a Resolved,
    pub admitted: &'a Admitted,
    pub id: String,
    pub to: String,
    pub parsed: &'a ParsedMail,
    pub raw: &'a [u8],
    pub meta: Meta,
}

/// What a delivery carries beside the message.
pub(super) struct Meta {
    pub received_at: chrono::DateTime<chrono::Utc>,
    pub verdicts: Verdicts,
    pub test: bool,
    pub released_by: Option<Uuid>,
}

async fn receive(env: &Env<'_>, request: MailRequest<'_>) -> Result<MailOutcome, MailError> {
    let outcome = match resolve::resolve(env.db, &request.target).await? {
        Some(target) => {
            let outcome = match delivered_before(&target, &request).await? {
                Some(duplicate) => duplicate,
                None => receive_at(env, &target, &request).await?,
            };
            audit::record(env.db, (&target.app, &target.environment), &outcome).await;
            log_refusal(env, &target, &request, &outcome).await;
            outcome
        }
        None => MailOutcome::NoSuchAddress,
    };
    if !request.test {
        metrics::outcome(&outcome);
    }
    Ok(outcome)
}

/// Say a refused message in the log; it is the last thing done with it.
async fn log_refusal(
    env: &Env<'_>,
    target: &Resolved,
    request: &MailRequest<'_>,
    outcome: &MailOutcome,
) {
    let to = to_of(env, target, request).await.unwrap_or_default();
    log::rejected(env.db, target, (request, to), outcome).await;
}

/// The run this same message started before, when the receiving service shows
/// it again. A delivery with no source id is nobody's repeat.
async fn delivered_before(
    target: &Resolved,
    request: &MailRequest<'_>,
) -> Result<Option<MailOutcome>, MailError> {
    if request.source_id.is_none() {
        return Ok(None);
    }
    let id = input::mail_id(request.source_id, request.received_at);
    let run_id = mail_receipts::run_of(target.app.id, &target.environment, &id)
        .await
        .map_err(|e| MailError::Failed(format!("reading the receipt failed: {e}")))?;
    Ok(run_id.map(|run_id| MailOutcome::Duplicate { id, run_id }))
}

/// What steps 2-6 find for a resolved target: the function that takes its
/// mail, its sender policy and the build's retention.
#[derive(Default)]
pub(super) struct Admitted {
    pub function: String,
    allow_from: Vec<String>,
    retention: RetentionPolicy,
}

/// [`Admitted`], or the outcome that ends the delivery here.
async fn admit(
    env: &Env<'_>,
    target: &Resolved,
) -> Result<Result<Admitted, MailOutcome>, MailError> {
    if refuse_while_paused(oxy_feature_flags::port(), &target.app).is_err() {
        return Ok(Err(MailOutcome::Paused));
    }
    let Some(function) = resolve::mail_function(env.db, target).await? else {
        return Ok(Err(MailOutcome::NoSuchAddress));
    };
    if refuse_while_function_paused(&target.app, &function.name).is_err() {
        return Ok(Err(MailOutcome::Paused));
    }
    Ok(Ok(Admitted {
        function: function.name,
        allow_from: function.contract.allow_from,
        retention: function.retention,
    }))
}

async fn receive_at(
    env: &Env<'_>,
    target: &Resolved,
    request: &MailRequest<'_>,
) -> Result<MailOutcome, MailError> {
    let admitted = match admit(env, target).await? {
        Ok(admitted) => admitted,
        Err(MailOutcome::Paused) if request.hold_when_paused => {
            return hold_paused(env, target, request).await;
        }
        Err(outcome) => return Ok(outcome),
    };
    let Some(parsed) = parse::parse(request.raw, MAX_PART_BYTES) else {
        return Ok(MailOutcome::Unreadable);
    };
    let id = input::mail_id(request.source_id, request.received_at);
    let mut decision =
        sender_decision(env, target, &admitted, (&parsed, &request.verdicts)).await?;
    if !request.test {
        decision = limits::apply(env.db, target, parsed.from.as_deref(), decision).await;
    }
    if let Decision::Drop(reason) = decision {
        return Ok(MailOutcome::Dropped { id, reason });
    }
    let delivery = delivery_of(env, (target, &admitted), (request, &parsed), id).await?;
    match decision {
        Decision::Hold(reason) => hold(&delivery, reason).await,
        _ => deliver(env, &delivery).await,
    }
}

/// Step 4: what the sender policy makes of a parsed message.
async fn sender_decision(
    env: &Env<'_>,
    target: &Resolved,
    admitted: &Admitted,
    (parsed, verdicts): (&ParsedMail, &Verdicts),
) -> Result<Decision, MailError> {
    let is_member = match parsed.from.as_deref() {
        Some(from) => resolve::sender_is_member(env.db, target.app.org_id, from).await?,
        None => false,
    };
    let allowed = allowed_senders(
        (target.app.id, &target.environment),
        parsed.from.as_deref(),
        &admitted.allow_from,
    )
    .await?;
    let sender = Sender {
        from: parsed.from.as_deref(),
        ambiguous: parsed.ambiguous_from,
        is_member,
    };
    Ok(policy::decide(verdicts, sender, &allowed))
}

/// The senders the policy judges `from` against: the manifest's `allowFrom`,
/// and the entries a person added for this environment that match it.
async fn allowed_senders(
    (app_id, environment): (Uuid, &AppEnvironment),
    from: Option<&str>,
    manifest: &[String],
) -> Result<Vec<String>, MailError> {
    let mut allowed = manifest.to_vec();
    if let Some(from) = from {
        let added = mail_senders::matching(app_id, environment, from)
            .await
            .map_err(|e| MailError::Failed(format!("reading allowed senders failed: {e}")))?;
        allowed.extend(added);
    }
    Ok(allowed)
}

/// The message as a delivery of `request` to the resolved `target`.
async fn delivery_of<'a>(
    env: &Env<'_>,
    (target, admitted): (&'a Resolved, &'a Admitted),
    (request, parsed): (&'a MailRequest<'_>, &'a ParsedMail),
    id: String,
) -> Result<Delivery<'a>, MailError> {
    Ok(Delivery {
        target,
        admitted,
        id,
        to: to_of(env, target, request).await?,
        parsed,
        raw: request.raw,
        meta: Meta {
            received_at: request.received_at,
            verdicts: request.verdicts,
            test: request.test,
            released_by: request.released_by,
        },
    })
}

/// A paused app's or function's mail, when the caller asked for it held: a
/// virus is still dropped, the held store's hourly limit still stands, and nothing
/// else is judged (the function that
/// would judge the sender may not be known). The pause is the reason, so a
/// person releases it, through the pipeline, when the pause ends.
async fn hold_paused(
    env: &Env<'_>,
    target: &Resolved,
    request: &MailRequest<'_>,
) -> Result<MailOutcome, MailError> {
    let Some(parsed) = parse::parse(request.raw, MAX_PART_BYTES) else {
        return Ok(MailOutcome::Unreadable);
    };
    let id = input::mail_id(request.source_id, request.received_at);
    if request.verdicts.virus == Verdict::Fail {
        return Ok(MailOutcome::Dropped {
            id,
            reason: DropReason::Virus,
        });
    }
    // A pause does not make the held store any larger.
    let decision = Decision::Hold(HoldReason::Paused);
    let decision = limits::apply(env.db, target, parsed.from.as_deref(), decision).await;
    if let Decision::Drop(reason) = decision {
        return Ok(MailOutcome::Dropped { id, reason });
    }
    // Nothing held reads who would take it: a release asks again.
    let unknown = Admitted::default();
    let delivery = delivery_of(env, (target, &unknown), (request, &parsed), id).await?;
    hold(&delivery, HoldReason::Paused).await
}

/// Where the message was sent: the address it came to, else the environment's
/// own.
async fn to_of(
    env: &Env<'_>,
    target: &Resolved,
    request: &MailRequest<'_>,
) -> Result<String, MailError> {
    match &request.target {
        oxy_custom_apps_runtime::mail_intake::MailTarget::Address(a) => Ok(a.trim().to_lowercase()),
        _ => resolve::address_for(env.db, target).await,
    }
}

/// Step 5: keep the message outside the app's reach.
async fn hold(d: &Delivery<'_>, reason: HoldReason) -> Result<MailOutcome, MailError> {
    let held = HeldMail {
        id: d.id.clone(),
        from: d.parsed.from.clone(),
        from_name: d.parsed.from_name.clone(),
        subject: d
            .parsed
            .subject
            .chars()
            .take(input::SUBJECT_MAX_CHARS)
            .collect(),
        received_at: d.meta.received_at,
        reason,
        to: d.to.clone(),
        verdicts: d.meta.verdicts,
        test: d.meta.test,
        size: d.raw.len() as u64,
        attachment_count: d.parsed.attachments.len(),
    };
    let meta = serde_json::to_vec(&held).map_err(|e| MailError::Failed(e.to_string()))?;
    let message = (d.raw.to_vec(), meta);
    let (app, environment) = (d.target.app.id, &d.target.environment);
    let failed = |e: oxy_shared::custom_apps_planes::storage::StorageError| {
        MailError::Failed(format!("holding the message failed: {e}"))
    };
    // A message being released is already held and already counted: it is
    // rewritten in place, whatever the listing shows (the ceiling's count is
    // truncated, so it may not include this id).
    let put = if d.meta.released_by.is_some() {
        held_mail::put(app, environment, &d.id, message)
            .await
            .map_err(failed)?;
        held_mail::Held::Stored
    } else {
        held_mail::put_within_ceiling(app, environment, &d.id, message)
            .await
            .map_err(failed)?
    };
    if matches!(put, held_mail::Held::Full) {
        tracing::warn!(app_id = %app, mail_id = %d.id, "mail in: held mail is full; dropped");
    }
    Ok(match put {
        held_mail::Held::Stored => {
            log::held(d, reason).await;
            MailOutcome::Held {
                id: d.id.clone(),
                reason,
            }
        }
        held_mail::Held::Full => MailOutcome::Dropped {
            id: d.id.clone(),
            reason: DropReason::HeldFull,
        },
    })
}

/// Step 6: store the parts, then queue the function once per mail id. A full
/// store holds the message instead.
async fn deliver(env: &Env<'_>, d: &Delivery<'_>) -> Result<MailOutcome, MailError> {
    let plan = match store::store(env.db, d.target, (&d.id, d.parsed), &d.admitted.retention).await
    {
        Ok(plan) => plan,
        Err(StoreError::Full) => return hold(d, HoldReason::StorageFull).await,
        Err(StoreError::Failed(why)) => return Err(MailError::Failed(why)),
    };
    let mail = MailInput {
        id: d.id.clone(),
        to: d.to.clone(),
        from: d.parsed.from.clone(),
        from_name: d.parsed.from_name.clone(),
        subject: d.parsed.subject.clone(),
        received_at: d.meta.received_at,
        text: plan.text,
        html: plan.html,
        attachments: plan.attachments,
        skipped: plan.skipped,
        verdicts: d.meta.verdicts,
        auto_submitted: d.parsed.auto_submitted,
        test: d.meta.test,
        released_by: d.meta.released_by,
    };
    let input = input::function_input(&mail);
    let function = &d.admitted.function;
    let outcome = queue(env, (d.target, function), &d.id, input.clone()).await?;
    if let Some(run_id) = outcome.run_id() {
        leave_receipt(d, run_id).await;
        log::delivered(d, input, run_id).await;
    }
    Ok(outcome)
}

/// Start `function` on `input`, once per mail id while a run of it is live.
async fn queue(
    env: &Env<'_>,
    (target, function): (&Resolved, &str),
    id: &str,
    input: serde_json::Value,
) -> Result<MailOutcome, MailError> {
    let asked = Asked {
        trigger: FunctionJobTrigger::Mail,
        environment: &target.environment,
        credential_token_id: None,
    };
    let to = (target.app.id, function);
    let queued = check_run::trigger_once((env.db, env.queue), to, input, (asked, id)).await;
    match queued {
        Ok(queued) => Ok(MailOutcome::Delivered {
            id: id.to_string(),
            run_id: queued.run_id().to_string(),
        }),
        // The build moved to one without the mail function since step 2.
        Err(TriggerError::NoMail { .. } | TriggerError::FunctionNotFound(_)) => {
            Ok(MailOutcome::NoSuchAddress)
        }
        Err(e) => Err(MailError::Failed(e.to_string())),
    }
}

/// Give the function a delivered message again: what it was given, read back
/// from the log, to whichever function takes the mail now.
async fn run_again(
    env: &Env<'_>,
    (app_id, environment): (Uuid, &AppEnvironment),
    id: &str,
) -> Result<MailOutcome, MailError> {
    let not_kept = || MailError::NotKept(id.to_string());
    let Some((LogState::Delivered { .. }, record)) =
        open::logged((app_id, environment), id).await?
    else {
        return Err(not_kept());
    };
    let input = record.input.clone().ok_or_else(not_kept)?;
    let target = oxy_custom_apps_runtime::mail_intake::MailTarget::Environment {
        app_id,
        environment: environment.clone(),
    };
    let Some(target) = resolve::resolve(env.db, &target).await? else {
        return Ok(MailOutcome::NoSuchAddress);
    };
    let admitted = match admit(env, &target).await? {
        Ok(admitted) => admitted,
        Err(outcome) => return Ok(outcome),
    };
    let outcome = queue(env, (&target, &admitted.function), id, input).await?;
    if let Some(run_id) = outcome.run_id() {
        let ran = (admitted.function.clone(), run_id);
        log::run_again((app_id, environment), record, ran).await;
    }
    Ok(outcome)
}

/// A release that ends in a refusal (a paused message that turned out to hold a
/// virus); [`hold`] and [`deliver`] have said the rest.
async fn log_release(env: &Env<'_>, d: &Delivery<'_>, outcome: &MailOutcome) {
    let MailOutcome::Dropped { .. } = outcome else {
        return;
    };
    let request = MailRequest {
        target: oxy_custom_apps_runtime::mail_intake::MailTarget::Address(d.to.clone()),
        raw: d.raw,
        verdicts: d.meta.verdicts,
        source_id: None,
        received_at: d.meta.received_at,
        test: d.meta.test,
        released_by: d.meta.released_by,
        hold_when_paused: false,
    };
    log::rejected(env.db, d.target, (&request, d.to.clone()), outcome).await;
}

/// Best effort: the run is queued, and failing the delivery now would only
/// start it again. Without a receipt a repeat is still caught while the run is
/// live.
async fn leave_receipt(d: &Delivery<'_>, run_id: &str) {
    let (app, environment) = (d.target.app.id, &d.target.environment);
    if let Err(e) = mail_receipts::put(app, environment, &d.id, run_id).await {
        tracing::warn!(app_id = %app, mail_id = %d.id, error = %e, "mail in: no receipt was left");
    }
}

/// A person's release of a held message: the pauses and the function still
/// apply, the sender policy does not; delivered, it leaves the held store.
async fn release(
    env: &Env<'_>,
    (app_id, environment): (Uuid, &AppEnvironment),
    id: &str,
    released_by: Uuid,
) -> Result<MailOutcome, MailError> {
    let target = oxy_custom_apps_runtime::mail_intake::MailTarget::Environment {
        app_id,
        environment: environment.clone(),
    };
    let Some(target) = resolve::resolve(env.db, &target).await? else {
        return Ok(MailOutcome::NoSuchAddress);
    };
    let held = open::held_message((app_id, environment), id)
        .await?
        .ok_or_else(|| MailError::NotHeld(id.to_string()))?;
    let admitted = match admit(env, &target).await? {
        Ok(admitted) => admitted,
        Err(outcome) => return Ok(outcome),
    };
    let Some(parsed) = parse::parse(&held.raw, MAX_PART_BYTES) else {
        return Ok(MailOutcome::Unreadable);
    };
    // Mail held only because of a pause never met the sender policy (the
    // function, and its `allowFrom`, may have been unknown): it does now. A
    // message held for a policy reason is a person's to override.
    let decision = if held.meta.reason == HoldReason::Paused {
        sender_decision(env, &target, &admitted, (&parsed, &held.meta.verdicts)).await?
    } else {
        Decision::Deliver
    };
    let delivery = Delivery {
        target: &target,
        admitted: &admitted,
        id: held.meta.id.clone(),
        to: held.meta.to.clone(),
        parsed: &parsed,
        raw: &held.raw,
        meta: Meta {
            received_at: held.meta.received_at,
            verdicts: held.meta.verdicts,
            test: held.meta.test,
            released_by: Some(released_by),
        },
    };
    let outcome = match decision {
        Decision::Hold(reason) => hold(&delivery, reason).await?,
        Decision::Drop(reason) => MailOutcome::Dropped {
            id: held.meta.id.clone(),
            reason,
        },
        Decision::Deliver => deliver(env, &delivery).await?,
    };
    // Only a delivery or a virus drop ends the held copy.
    if matches!(
        outcome,
        MailOutcome::Delivered { .. }
            | MailOutcome::Dropped {
                reason: DropReason::Virus,
                ..
            }
    ) {
        held_mail::delete(app_id, environment, id)
            .await
            .map_err(|e| MailError::Failed(format!("removing the held message failed: {e}")))?;
    }
    log_release(env, &delivery, &outcome).await;
    audit::record(env.db, (&target.app, &target.environment), &outcome).await;
    Ok(outcome)
}

#[cfg(test)]
#[path = "pipeline_tests.rs"]
mod tests;
