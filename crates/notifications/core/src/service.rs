//! [`NotificationService`], this domain's one implementation of its driver
//! ports (`oxy_notifications_contracts`), over the driven ports in
//! [`crate::ports`]: `AppNotifications` here, `PlatformNotices` beside the
//! platform notice writes (`crate::platform::port`). `oxy-server` builds it once and hands it to each caller as
//! a required value (`crates/server/src/notifications_ports.rs`).
//!
//! The database is the caller's: the ports are generic over it, and this
//! implements them for `sea_orm::DatabaseConnection`.

use std::sync::Arc;

use async_trait::async_trait;
use oxy_notifications_contracts::app::{
    AppAudience, AppNotice, AppNotifications, AppNotified, AppSender, AudienceMember, Delivery,
    NotifyError,
};
use oxy_notifications_contracts::input::{EmailRequest, NotifyInput};
use oxy_shared::custom_app_environment::AppEnvironment;
use sea_orm::{DatabaseConnection, EntityTrait};
use uuid::Uuid;

use crate::ports::{AppHosts, DeliveryQueue, InboxWriter, RoleAssignments};
use crate::send::{AppRef, EmailContent, Outgoing, SendError, Sent, send, thread_key};
use crate::{audience, compose, recipients};

/// The notifications domain's driver ports, over its driven ones.
pub struct NotificationService {
    inbox: Arc<dyn InboxWriter>,
    hosts: Arc<dyn AppHosts>,
    roles: Arc<dyn RoleAssignments>,
    queue: Arc<DeliveryQueue>,
}

/// What [`NotificationService`] writes and reads through, each the one
/// adapter of its port.
pub struct ServicePorts {
    /// The org's inbox store (`oxy_oltp::inbox`).
    pub inbox: Arc<dyn InboxWriter>,
    /// Where the deployment is reached, for an email's link.
    pub hosts: Arc<dyn AppHosts>,
    /// The operating graph's role reads, for a target that names a role.
    pub roles: Arc<dyn RoleAssignments>,
    /// The durable task queue a delivery is queued on.
    pub queue: Arc<DeliveryQueue>,
}

impl NotificationService {
    pub fn new(ports: ServicePorts) -> Self {
        let ServicePorts {
            inbox,
            hosts,
            roles,
            queue,
        } = ports;
        Self {
            inbox,
            hosts,
            roles,
            queue,
        }
    }

    /// The durable task queue a delivery is queued on; the platform notices'
    /// writes (`platform::port`) queue through it too.
    pub(crate) fn queue(&self) -> &DeliveryQueue {
        self.queue.as_ref()
    }

    /// Send `input` to `users` from `sender`: the title (and an app's own
    /// subject) prefixed with `prefix`, the email composed, the content kept
    /// and the delivery queued.
    async fn send_to(
        &self,
        db: &DatabaseConnection,
        (sender, input, critical): (&AppSender, NotifyInput, bool),
        users: Vec<Uuid>,
        prefix: &str,
    ) -> Result<Sent, NotifyError> {
        let title = format!("{prefix}{}", input.title);
        let email = self
            .compose_email(db, sender, &input, &title, prefix)
            .await?;
        let out = Outgoing {
            org_id: sender.org_id,
            app: Some(AppRef {
                id: sender.app_id,
                slug: sender.app_slug.clone(),
                name: sender.app_name.clone(),
            }),
            environment: sender.environment.clone(),
            workspace_id: Some(sender.workspace_id),
            kind: input.kind,
            critical,
            title,
            body: input.body,
            link: input.link,
            email,
            slack: input.slack,
            idempotency_key: input.idempotency_key,
            thread_key: input
                .thread
                .as_deref()
                .map(|t| thread_key(Some(sender.app_id), t)),
            recipients: users,
        };
        send(db, self.inbox.as_ref(), self.queue.as_ref(), out)
            .await
            .map_err(|e| match e {
                SendError::NoStore(e) => NotifyError::NoStore(e),
                other => NotifyError::Failed(other.to_string()),
            })
    }

    /// The email a call asked for ([`compose::email`]), with the app as the
    /// sender and its environment's host in the link. `None` when it asked
    /// for none, before anything is read.
    async fn compose_email(
        &self,
        db: &DatabaseConnection,
        sender: &AppSender,
        input: &NotifyInput,
        title: &str,
        prefix: &str,
    ) -> Result<Option<EmailContent>, NotifyError> {
        if matches!(input.email, EmailRequest::None) {
            return Ok(None);
        }
        let environment = AppEnvironment::parse(&sender.environment).ok_or_else(|| {
            NotifyError::Failed(format!(
                "`{}` is not an app environment",
                sender.environment
            ))
        })?;
        let org_slug = org_slug(db, sender.org_id).await;
        let from = compose::Sender {
            app_name: &sender.app_name,
            app_slug: &sender.app_slug,
            org_slug: org_slug.as_deref(),
            environment: &environment,
            hosts: self.hosts.as_ref(),
        };
        Ok(compose::email(&from, input, title, prefix))
    }
}

#[async_trait]
impl AppNotifications<DatabaseConnection> for NotificationService {
    async fn notify(
        &self,
        db: &DatabaseConnection,
        notice: AppNotice,
    ) -> Result<AppNotified, NotifyError> {
        let AppNotice {
            sender,
            input,
            critical,
            delivery,
        } = notice;
        // Resolved either way: outside production, so the answer says who
        // production would have told.
        let (named, skipped) = recipients::resolve(
            db,
            self.roles.as_ref(),
            sender.org_id,
            sender.app_id,
            &input.targets,
        )
        .await
        .map_err(NotifyError::Recipients)?;
        match delivery {
            Delivery::AsAsked => {
                let sent = self
                    .send_to(db, (&sender, input, critical), named, "")
                    .await?;
                Ok(AppNotified {
                    sent,
                    skipped,
                    would_reach: None,
                })
            }
            Delivery::InvokerOnly { invoker } => {
                let prefix = format!("[{}] ", sender.environment);
                let sent = self
                    .send_to(db, (&sender, input, critical), vec![invoker], &prefix)
                    .await?;
                Ok(AppNotified {
                    sent,
                    skipped: Vec::new(),
                    would_reach: Some(named.len()),
                })
            }
        }
    }

    async fn audience(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        app_id: Uuid,
    ) -> Result<AppAudience, String> {
        let found = audience::app_audience(db, org_id, app_id).await?;
        Ok(AppAudience {
            ids: found.ids,
            members: found
                .members
                .into_iter()
                .map(|m| AudienceMember {
                    user_id: m.user_id,
                    role: m.role.as_str().to_string(),
                })
                .collect(),
        })
    }
}

/// The app's org slug, for a link that leaves the product. `None` when it
/// cannot be read: the email then goes without a button rather than not at
/// all.
async fn org_slug(db: &DatabaseConnection, org_id: Uuid) -> Option<String> {
    entity::organizations::Entity::find_by_id(org_id)
        .one(db)
        .await
        .ok()
        .flatten()
        .map(|o| o.slug)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// A sandbox handle `is_valid_dev_handle` accepts: lowercase letters and
    /// digits in dash-separated runs, at most `DEV_HANDLE_MAX_LEN` bytes.
    fn handle() -> impl Strategy<Value = String> {
        prop::collection::vec("[a-z0-9]{1,4}", 1..5)
            .prop_map(|runs| runs.join("-"))
            .prop_filter("a handle fits a DNS label", |h| {
                oxy_shared::custom_app_environment::is_valid_dev_handle(h)
            })
    }

    fn environment() -> impl Strategy<Value = AppEnvironment> {
        prop_oneof![
            Just(AppEnvironment::Production),
            Just(AppEnvironment::Staging),
            handle().prop_map(|handle| AppEnvironment::Dev { handle }),
        ]
    }

    proptest! {
        /// The host hands its environment over as `AppEnvironment::name`
        /// (`AppSender::environment`), and the email's link is built from
        /// what that parses back to: every environment survives the trip.
        #[test]
        fn an_environment_survives_the_contract(env in environment()) {
            prop_assert_eq!(AppEnvironment::parse(&env.name()), Some(env));
        }
    }
}
