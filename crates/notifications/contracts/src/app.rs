//! [`AppNotifications`], the driver port a custom app's function host reaches
//! notifications through: `ctx.notify`'s send, once the host's own gates have
//! passed, and an app's audience, which `ctx.org.*` reads.
//!
//! The host keeps what is the function's: the `notify` capability, the
//! per-invocation cap, the payload's parse ([`crate::input::parse`]), the kind
//! gate, held and captured calls, the store check, and which environment
//! routes a call to the invoking user alone ([`Delivery`]). Notifications does
//! the rest: who the targets are, the email, the content, the inbox rows and
//! the queued delivery. Its one implementation is
//! `oxy_notifications::service::NotificationService`, which `oxy-server` builds.
//!
//! **The database is the caller's.** The trait is generic over `Db`, the
//! handle to Oxy's own database the host already holds, so this crate names no
//! database library and a send reads and writes exactly where the host does.
//! Holders name it as `dyn AppNotifications<sea_orm::DatabaseConnection>`,
//! the way the kernel `RunQueue<Tx>` is held.

use std::collections::HashSet;

use async_trait::async_trait;
use serde_json::Value;
use uuid::Uuid;

use crate::input::NotifyInput;

/// The custom app a notification comes from, and where it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSender {
    pub org_id: Uuid,
    pub app_id: Uuid,
    pub app_slug: String,
    pub app_name: String,
    /// The workspace the delivery run is recorded under.
    pub workspace_id: Uuid,
    /// The sending run's environment, as `AppEnvironment::name` writes it
    /// (`production`, `staging`, `dev-<handle>`).
    pub environment: String,
}

/// Who a notification goes to. The host decides which, from its environment
/// policy; notifications only carries it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// Everyone the call names, within the app's audience (production).
    AsAsked,
    /// The invoking user alone, whoever the call named, the title and an
    /// app's own subject prefixed `[<environment>] ` (outside production).
    InvokerOnly { invoker: Uuid },
}

/// One `ctx.notify` call, parsed and past the host's gates.
#[derive(Debug, Clone)]
pub struct AppNotice {
    pub sender: AppSender,
    pub input: NotifyInput,
    /// The kind is critical: a person's mute does not stop it.
    pub critical: bool,
    pub delivery: Delivery,
}

/// What a send did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    /// The send's id — also the content row's.
    pub id: Uuid,
    pub recipients: usize,
    /// An earlier send with the same idempotency key answered instead.
    pub deduplicated: bool,
}

/// A target that reached nobody, and why — returned to the app as it named it.
#[derive(Debug, Clone, PartialEq)]
pub struct Skipped {
    pub target: Value,
    pub reason: &'static str,
}

/// What one [`AppNotifications::notify`] did.
#[derive(Debug, Clone, PartialEq)]
pub struct AppNotified {
    pub sent: Sent,
    /// The targets that reached nobody: always empty for
    /// [`Delivery::InvokerOnly`].
    pub skipped: Vec<Skipped>,
    /// For [`Delivery::InvokerOnly`], how many people the call would have
    /// reached as asked; `None` as asked.
    pub would_reach: Option<usize>,
}

/// Why a notification was not sent. Each carries the words the host shows
/// (it adds its own label in front of the last two).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotifyError {
    /// The targets could not be resolved; the resolver's own words, shown as
    /// they are.
    #[error("{0}")]
    Recipients(String),
    /// The org has no store to keep notification content in. The store's own
    /// words.
    #[error("{0}")]
    NoStore(String),
    /// The send failed: the org's store refused or could not be reached, or
    /// Oxy's own bookkeeping failed.
    #[error("{0}")]
    Failed(String),
}

/// One member of an app's org, as the audience read them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudienceMember {
    pub user_id: Uuid,
    /// Their org role as stored (`owner`, `admin`, `member`).
    pub role: String,
}

/// Who can reach an app, and the org's members (every one of them is in
/// `ids`), so a caller that needs their roles does not read them again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppAudience {
    pub ids: HashSet<Uuid>,
    pub members: Vec<AudienceMember>,
}

/// Notifications, as a custom app's function host reaches it, over the
/// host's own handle to Oxy's database (`Db`).
#[async_trait]
pub trait AppNotifications<Db: Sync>: Send + Sync {
    /// Send one `ctx.notify` call: resolve its targets (for
    /// [`Delivery::InvokerOnly`] too, to count who it would have reached),
    /// compose its email, keep its content in the org's store, and write its
    /// inbox rows and queued delivery.
    async fn notify(&self, db: &Db, notice: AppNotice) -> Result<AppNotified, NotifyError>;

    /// The people `app_id` of `org_id` can reach: the one audience rule
    /// `ctx.notify`, `ctx.org.people()` and `ctx.org.assignments()` share.
    /// `Err` is the read's own words.
    async fn audience(&self, db: &Db, org_id: Uuid, app_id: Uuid) -> Result<AppAudience, String>;
}
