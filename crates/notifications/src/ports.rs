//! What the notification write path asks of the stores it does not own.
//!
//! Each is an infrastructure crate (or another context) this domain does not
//! name (domain phase S2), so each goes out through a port here, and a surface
//! that sends hands in the adapter as a required parameter:
//!
//! - [`InboxWriter`]: a notification's content is the org's, so it is kept in
//!   the org's OLTP store, not in Oxy's database ([`super::send`], step 2);
//!   the adapter is over `oxy_oltp::inbox`.
//! - [`DeliveryQueue`]: the delivery run and its task, queued in the send's own
//!   transaction ([`super::task`]). Not a port of this domain's own: it is the
//!   kernel `RunQueue` (domain R2), whose one adapter is
//!   `agentic_runtime::run_queue::DurableRunQueue`, built by oxy-server.
//! - [`AppHosts`]: where an app's environment and the admin console are
//!   reached, for a link that leaves the product ([`super::links`]); the
//!   adapter is over `oxy_host_dispatch::custom_apps_host_dispatch`.
//! - [`RoleAssignments`]: who holds a role, for a `ctx.notify` that names one
//!   ([`super::recipients`]); the adapter is over the operating graph's reads.

use agentic_core::run_queue::RunQueue;
use async_trait::async_trait;
use sea_orm::{DatabaseConnection, DatabaseTransaction};
use uuid::Uuid;

use oxy_shared::custom_app_environment::AppEnvironment;

/// What one notification says. Everything here is the org's content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxContent {
    /// Also the `notification_sends` id and every recipient signal's
    /// `message_id`.
    pub id: Uuid,
    pub app_id: Option<Uuid>,
    pub kind: String,
    pub title: String,
    pub body: Option<String>,
    /// Relative: to the app's root for an app's notification, to the product
    /// for a platform one. The reader resolves it against wherever it is.
    pub link: Option<String>,
    pub email_subject: Option<String>,
    pub email_html: Option<String>,
    pub email_text: Option<String>,
}

/// Why the content was not written. Each carries the store's own words, which
/// the caller shows (an operator acts on "provision one with `oxyc oltp
/// provision`").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InboxWriteError {
    /// The org has no store to keep notification content in, or it is not
    /// active: an operator fixes it by provisioning.
    NoStore(String),
    /// The org's store refused or could not be reached.
    Store(String),
}

/// The org's inbox store, written before any signal points at the content.
#[async_trait]
pub trait InboxWriter: Send + Sync {
    /// Write `content` to `org_id`'s inbox. `control` is Oxy's own database,
    /// where the store's registration is read.
    async fn write(
        &self,
        control: &DatabaseConnection,
        org_id: Uuid,
        content: &InboxContent,
    ) -> Result<(), InboxWriteError>;
}

/// The durable task queue, written inside the caller's transaction so a queued
/// delivery can never refer to a send that rolled back. The kernel `RunQueue`
/// port over a `sea_orm` transaction: the delivery is one run and its root
/// task, which is exactly what `RunQueue::submit_root` writes, so this domain
/// needs no port of its own (same alias as `oxy_metric_monitoring::notify`).
pub type DeliveryQueue = dyn RunQueue<DatabaseTransaction>;

/// Where this deployment is reached, for a link in an email or a Slack message.
pub trait AppHosts: Send + Sync {
    /// The admin console's origin (`https://app.oxygen-hq.com`), or `None`
    /// when the deployment does not know its own address (`OXY_API_URL`
    /// unset).
    fn admin_base_url(&self) -> Option<String>;
    /// `environment`'s own host for app `app_slug` of org `org_slug`, ending in
    /// `/`, or `None` when the deployment has no custom-apps zone.
    fn environment_url(
        &self,
        environment: &AppEnvironment,
        org_slug: &str,
        app_slug: &str,
    ) -> Option<String>;
}

/// One person holding one role, optionally at one place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleHolder {
    pub user_id: Uuid,
    pub role_id: Uuid,
    pub role_name: String,
}

/// The org's role assignments, read for a `ctx.notify` that names a role.
#[async_trait]
pub trait RoleAssignments: Send + Sync {
    /// Every assignment in `org_id`, narrowed to `location` when one is given.
    /// `Err` is the read's own words.
    async fn holders(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        location: Option<Uuid>,
    ) -> Result<Vec<RoleHolder>, String>;
}
