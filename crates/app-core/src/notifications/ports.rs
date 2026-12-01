//! What the notification write path asks of the stores it does not own.
//!
//! A notification's content is the org's, so it is kept in the org's OLTP
//! store, not in Oxy's database ([`super::send`], step 2). That store is
//! `oxy-oltp`'s, an infrastructure crate this domain does not name (domain
//! phase S2): the write goes out through [`InboxWriter`], and a surface that
//! sends hands in the adapter over `oxy_oltp::inbox` as a required parameter.

use async_trait::async_trait;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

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
