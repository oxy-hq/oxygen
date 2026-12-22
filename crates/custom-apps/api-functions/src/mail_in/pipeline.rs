//! The intake: a delivery in, an outcome out (§4).
//!
//! 1. resolve the app and environment; unknown is `NoSuchAddress`;
//! 2. the pauses, in the webhook's order: the org switch, the app's, the
//!    function's: `Paused`, so the sender keeps the message and retries;
//! 3. parse, or `Unreadable`;
//! 4. the sender policy ([`policy::decide`]): drop, hold, or deliver;
//! 5. a held message goes outside the app's silo, nothing queued;
//! 6. a delivered one is stored in the silo and queued once per mail id.
//!
//! A person's release runs step 6 on a held message, with no policy.

use std::sync::Arc;

use agentic_core::task_queue::TaskQueue;
use async_trait::async_trait;
use oxy_custom_apps::storage::held_mail;
use oxy_custom_apps_runtime::function_trigger::{Asked, FunctionJobTrigger, TriggerError};
use oxy_custom_apps_runtime::mail_intake::{
    HeldMail, HoldReason, MailError, MailIntake, MailOutcome, MailRequest, Verdicts,
};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{DatabaseConnection, DatabaseTransaction};
use uuid::Uuid;

use super::audit;
use super::input::{self, MailInput};
use super::parse::{self, ParsedMail};
use super::policy::{self, Decision};
use super::resolve::{self, Resolved};
use super::store::{self, MAX_PART_BYTES, StoreError};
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
}

struct Env<'a> {
    db: &'a DatabaseConnection,
    queue: &'a dyn TaskQueue<DatabaseTransaction>,
}

/// One message on its way to a function: everything step 6 and a hold need.
struct Delivery<'a> {
    target: &'a Resolved,
    function: &'a str,
    id: String,
    to: String,
    parsed: &'a ParsedMail,
    raw: &'a [u8],
    meta: Meta,
}

/// What a delivery carries beside the message.
struct Meta {
    received_at: chrono::DateTime<chrono::Utc>,
    verdicts: Verdicts,
    test: bool,
    released_by: Option<Uuid>,
}

async fn receive(env: &Env<'_>, request: MailRequest<'_>) -> Result<MailOutcome, MailError> {
    let Some(target) = resolve::resolve(env.db, &request.target).await? else {
        return Ok(MailOutcome::NoSuchAddress);
    };
    let outcome = receive_at(env, &target, &request).await?;
    audit::record(env.db, (&target.app, &target.environment), &outcome).await;
    Ok(outcome)
}

/// What steps 2-6 find for a resolved target: the function that takes its
/// mail and the sender policy, or the outcome that ends the delivery here.
struct Admitted {
    function: String,
    allow_from: Vec<String>,
}

async fn admit(
    env: &Env<'_>,
    target: &Resolved,
) -> Result<Result<Admitted, MailOutcome>, MailError> {
    if refuse_while_paused(oxy_feature_flags::port(), &target.app).is_err() {
        return Ok(Err(MailOutcome::Paused));
    }
    let Some((function, contract)) = resolve::mail_function(env.db, target).await? else {
        return Ok(Err(MailOutcome::NoSuchAddress));
    };
    if refuse_while_function_paused(&target.app, &function).is_err() {
        return Ok(Err(MailOutcome::Paused));
    }
    Ok(Ok(Admitted {
        function,
        allow_from: contract.allow_from,
    }))
}

async fn receive_at(
    env: &Env<'_>,
    target: &Resolved,
    request: &MailRequest<'_>,
) -> Result<MailOutcome, MailError> {
    let admitted = match admit(env, target).await? {
        Ok(admitted) => admitted,
        Err(outcome) => return Ok(outcome),
    };
    let Some(parsed) = parse::parse(request.raw, MAX_PART_BYTES) else {
        return Ok(MailOutcome::Unreadable);
    };
    let id = input::mail_id(request.source_id, request.received_at);
    let is_member = match parsed.from.as_deref() {
        Some(from) => resolve::sender_is_member(env.db, target.app.org_id, from).await?,
        None => false,
    };
    let decision = policy::decide(
        &request.verdicts,
        parsed.from.as_deref(),
        is_member,
        &admitted.allow_from,
    );
    if decision == Decision::Drop {
        return Ok(MailOutcome::Dropped { id });
    }
    let to = to_of(env, target, request).await?;
    let delivery = Delivery {
        target,
        function: &admitted.function,
        id,
        to,
        parsed: &parsed,
        raw: request.raw,
        meta: Meta {
            received_at: request.received_at,
            verdicts: request.verdicts,
            test: request.test,
            released_by: request.released_by,
        },
    };
    match decision {
        Decision::Hold(reason) => hold(&delivery, reason).await,
        _ => deliver(env, &delivery).await,
    }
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
    held_mail::put(
        d.target.app.id,
        &d.target.environment,
        &d.id,
        (d.raw.to_vec(), meta),
    )
    .await
    .map_err(|e| MailError::Failed(format!("holding the message failed: {e}")))?;
    Ok(MailOutcome::Held {
        id: d.id.clone(),
        reason,
    })
}

/// Step 6: store the parts, then queue the function once per mail id. A full
/// store holds the message instead.
async fn deliver(env: &Env<'_>, d: &Delivery<'_>) -> Result<MailOutcome, MailError> {
    let plan = match store::store(env.db, d.target, &d.id, d.parsed).await {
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
        test: d.meta.test,
        released_by: d.meta.released_by,
    };
    let asked = Asked {
        trigger: FunctionJobTrigger::Mail,
        environment: &d.target.environment,
        credential_token_id: None,
    };
    let queued = check_run::trigger_once(
        (env.db, env.queue),
        (d.target.app.id, d.function),
        input::function_input(&mail),
        (asked, &d.id),
    )
    .await;
    match queued {
        Ok(queued) => Ok(MailOutcome::Delivered {
            id: d.id.clone(),
            run_id: queued.run_id().to_string(),
        }),
        // The build moved to one without the mail function since step 2.
        Err(TriggerError::NoMail { .. } | TriggerError::FunctionNotFound(_)) => {
            Ok(MailOutcome::NoSuchAddress)
        }
        Err(e) => Err(MailError::Failed(e.to_string())),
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
    let held = read_held(app_id, environment, id).await?;
    let admitted = match admit(env, &target).await? {
        Ok(admitted) => admitted,
        Err(outcome) => return Ok(outcome),
    };
    let Some(parsed) = parse::parse(&held.raw, MAX_PART_BYTES) else {
        return Ok(MailOutcome::Unreadable);
    };
    let delivery = Delivery {
        target: &target,
        function: &admitted.function,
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
    let outcome = deliver(env, &delivery).await?;
    if matches!(outcome, MailOutcome::Delivered { .. }) {
        held_mail::delete(app_id, environment, id)
            .await
            .map_err(|e| MailError::Failed(format!("removing the held message failed: {e}")))?;
    }
    audit::record(env.db, (&target.app, &target.environment), &outcome).await;
    Ok(outcome)
}

struct HeldMessage {
    raw: Vec<u8>,
    meta: HeldMail,
}

async fn read_held(
    app_id: Uuid,
    environment: &AppEnvironment,
    id: &str,
) -> Result<HeldMessage, MailError> {
    let not_held = || MailError::NotHeld(id.to_string());
    let failed =
        |e: oxy_shared::custom_apps_planes::storage::StorageError| MailError::Failed(e.to_string());
    let raw = held_mail::get_raw(app_id, environment, id)
        .await
        .map_err(failed)?
        .ok_or_else(not_held)?;
    let meta = held_mail::get_meta(app_id, environment, id)
        .await
        .map_err(failed)?
        .ok_or_else(not_held)?;
    let meta = serde_json::from_slice(&meta).map_err(|e| MailError::Failed(e.to_string()))?;
    Ok(HeldMessage { raw, meta })
}
