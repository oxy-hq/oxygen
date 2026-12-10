//! `ctx.notify` — tell people in this org something.
//!
//! The function names people (a user, a role at a location, a team) and the
//! platform does the rest, behind notifications' `AppNotifications` driver
//! port: who that is, the email, where the content is kept and the inbox row
//! written, and push, email and Slack per person on the queue. The function
//! never handles an address.
//!
//! Gates, here, in order: the `notify` capability (the broker's, from the op's
//! registry row; [`NOTIFY_CAPABILITY_MISSING`] is its words), the
//! per-invocation cap, the payload, the kind (declared in the manifest — it
//! is what a person mutes), the org's content store, then the environment. Outside production a
//! notification reaches the invoking user alone, title prefixed `[<env>]`, the way `ctx.email.send`
//! does; a run with no invoking user (a schedule) is refused there rather than
//! told to somebody nobody asked.

use serde_json::{Value, json};

use super::ProjectFunctionHost;
use oxy_custom_apps_runtime::env_policy::{self, HostOp, Target};
use oxy_notifications_contracts::app::{
    AppNotice, AppNotified, AppSender, Delivery, NotifyError, Sent, Skipped,
};
use oxy_notifications_contracts::input::{self, NotifyInput};

/// `ctx.notify` calls one invocation may make — the same bound as email: a
/// loop over rows belongs in one call naming many people, not many calls.
pub(super) const MAX_NOTIFY_PER_INVOCATION: usize = 20;

/// What a function without the `notify` capability sees
/// (`FunctionCapabilities::refuse`).
pub(super) const NOTIFY_CAPABILITY_MISSING: &str = "NotifyCapabilityMissing: this function has not declared the `notify` capability \
     (add \"notify\": { \"kinds\": { \"<kind>\": {} } } to its oxy-app.json entry)";

const NO_INVOKER_FIX: &str = "a notification outside production goes only to the invoking \
     user, and this run has none (a schedule, an Airway step or a manual run); call the \
     function from the app to try it";

impl ProjectFunctionHost {
    pub(super) async fn notify_op(&self, payload: Value) -> Result<Value, String> {
        // The gate is the broker's; the kinds are what it granted.
        let Some(kinds) = &self.caps.notify_kinds else {
            return Err(super::gate_bypassed(HostOp::Notify));
        };
        let n = self
            .notify_count
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        if n > MAX_NOTIFY_PER_INVOCATION {
            return Err(format!(
                "TooManyNotifications: this invocation exceeded the \
                 {MAX_NOTIFY_PER_INVOCATION}-notification limit — name everyone in one call's `to`"
            ));
        }
        let parsed = input::parse(&payload)?;
        let Some(&critical) = kinds.get(&parsed.kind) else {
            return Err(format!(
                "NotifyKindUndeclared: kind `{kind}` is not declared for this function (add \
                 \"notify\": {{ \"kinds\": {{ \"{kind}\": {{}} }} }} to its oxy-app.json entry) \
                 — a kind is what a person mutes, so each one is named up front",
                kind = parsed.kind
            ));
        };
        // Held where the policy holds it (a production run reading a branch):
        // answered, not thrown, the way a held email is.
        if self.holds(HostOp::Notify) {
            self.note_held(HostOp::Notify, ("notify", "", "SEND", &parsed.kind))
                .await;
            return Ok(env_policy::held_notify_result(
                &payload,
                &self.held_error(HostOp::Notify),
            ));
        }
        // Captured, not sent: nobody is resolved and no store is written, so an
        // org with none can still try its notifications.
        let home = self.isolated_home(HostOp::Notify);
        if home == Some(Target::Outbox) {
            return self.capture_notify(&parsed).await;
        }
        // Before anyone is resolved: an org with no store to keep the content
        // in cannot notify anyone, and saying so costs one control-plane read.
        oxy_oltp::inbox::ensure_writable(&self.db, self.org_id)
            .await
            .map_err(|e| match e.is_not_provisioned() {
                true => format!("NotifyStoreMissing: {e}"),
                false => format!("NotifyFailed: {e}"),
            })?;
        self.notify_in_home(home, parsed, critical).await
    }

    /// Send where the policy's home for `ctx.notify` says: as asked in
    /// production, to the invoking user elsewhere.
    async fn notify_in_home(
        &self,
        home: Option<Target>,
        parsed: NotifyInput,
        critical: bool,
    ) -> Result<Value, String> {
        let target = ("notify", "", "SEND", "");
        match home {
            None => self.notify_as_asked(parsed, critical).await,
            Some(Target::InvokerNotify) if !self.policy.is_production() => {
                let Some(invoker) = self.identity.user_id else {
                    self.note_held(HostOp::Notify, target).await;
                    return Err(env_policy::refused_message(
                        HostOp::Notify,
                        self.policy.environment(),
                        NO_INVOKER_FIX,
                    ));
                };
                self.notify_invoker(parsed, critical, invoker).await
            }
            Some(_) => Err(self.misrouted(HostOp::Notify)),
        }
    }

    /// Production: everyone the call names, within the app's audience.
    async fn notify_as_asked(&self, parsed: NotifyInput, critical: bool) -> Result<Value, String> {
        let notified = self
            .send_notice(parsed, critical, Delivery::AsAsked)
            .await?;
        Ok(sent_json(&notified.sent, &notified.skipped, None))
    }

    /// Outside production: the invoking user alone, whoever the call named.
    async fn notify_invoker(
        &self,
        parsed: NotifyInput,
        critical: bool,
        invoker: uuid::Uuid,
    ) -> Result<Value, String> {
        let environment = self.policy.environment().name();
        // Resolved anyway, so the answer says who production would have told.
        let notified = self
            .send_notice(parsed, critical, Delivery::InvokerOnly { invoker })
            .await?;
        let would_reach = notified.would_reach.unwrap_or_default();
        tracing::info!(
            %environment,
            would_reach,
            "ctx.notify delivered to the invoking user only"
        );
        Ok(sent_json(
            &notified.sent,
            &[],
            Some(json!({
                "environment": environment,
                "deliveredTo": [invoker.to_string()],
                "wouldReach": would_reach,
            })),
        ))
    }

    /// The send, through notifications' driver port, from this app in this
    /// run's environment.
    async fn send_notice(
        &self,
        parsed: NotifyInput,
        critical: bool,
        delivery: Delivery,
    ) -> Result<AppNotified, String> {
        let notice = AppNotice {
            sender: AppSender {
                org_id: self.org_id,
                app_id: self.app_id,
                app_slug: self.identity.app_slug.clone(),
                app_name: self.app_name.clone(),
                workspace_id: self.project_id,
                environment: self.policy.environment().name(),
            },
            input: parsed,
            critical,
            delivery,
        };
        self.notifications
            .notify(&self.db, notice)
            .await
            .map_err(|e| match e {
                NotifyError::Recipients(e) => e,
                NotifyError::NoStore(e) => format!("NotifyStoreMissing: {e}"),
                NotifyError::Failed(e) => format!("NotifyFailed: {e}"),
            })
    }
}

fn sent_json(sent: &Sent, skipped: &[Skipped], environment: Option<Value>) -> Value {
    let mut out = json!({
        "notificationId": sent.id.to_string(),
        "recipients": sent.recipients,
        "skipped": skipped
            .iter()
            .map(|s| json!({ "target": s.target, "reason": s.reason }))
            .collect::<Vec<_>>(),
        "deduplicated": sent.deduplicated,
    });
    if let (Some(obj), Some(Value::Object(env))) = (out.as_object_mut(), environment) {
        obj.extend(env);
    }
    out
}
