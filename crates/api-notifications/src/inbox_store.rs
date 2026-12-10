//! The adapter for `oxy_notifications::ports::InboxWriter`: a
//! notification's content written to the org's OLTP store through
//! `oxy_oltp::inbox`.
//!
//! It lives here, beside the send it serves ([`crate::send::send`]), because a
//! surface never imports another (S3) and this crate already reads the same
//! store ([`crate::inbox_view`]). It only translates the store's answer; what is
//! written, and when, is decided in `oxy_notifications::send`.
//! The function host's `ctx.notify` and the console's test notification
//! write through it too, by way of `oxy-server`.

use async_trait::async_trait;
use oxy_notifications::ports::{InboxContent, InboxWriteError, InboxWriter};
use oxy_oltp::inbox::{self, InboxError, InboxMessage};
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// `oxy_oltp::inbox::write`, on the org's OLTP store.
pub struct OltpInbox;

#[async_trait]
impl InboxWriter for OltpInbox {
    async fn write(
        &self,
        control: &DatabaseConnection,
        org_id: Uuid,
        content: &InboxContent,
    ) -> Result<(), InboxWriteError> {
        inbox::write(control, org_id, &message(content))
            .await
            .map_err(refusal)
    }
}

fn message(c: &InboxContent) -> InboxMessage {
    InboxMessage {
        id: c.id,
        app_id: c.app_id,
        kind: c.kind.clone(),
        title: c.title.clone(),
        body: c.body.clone(),
        link: c.link.clone(),
        email_subject: c.email_subject.clone(),
        email_html: c.email_html.clone(),
        email_text: c.email_text.clone(),
    }
}

/// A store an operator fixes by provisioning, or a fault — in the store's own
/// words either way.
fn refusal(e: InboxError) -> InboxWriteError {
    if e.is_not_provisioned() {
        InboxWriteError::NoStore(e.to_string())
    } else {
        InboxWriteError::Store(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unprovisioned_store_is_no_store_and_a_fault_is_store_in_its_own_words() {
        let missing = InboxError::NotProvisioned(Uuid::nil());
        let words = missing.to_string();
        assert_eq!(refusal(missing), InboxWriteError::NoStore(words));
        assert!(matches!(
            refusal(InboxError::Inactive("failed".into())),
            InboxWriteError::NoStore(_)
        ));
        assert_eq!(
            refusal(InboxError::Query("boom".into())),
            InboxWriteError::Store("inbox query: boom".into())
        );
    }

    #[test]
    fn every_field_reaches_the_store() {
        let c = InboxContent {
            id: Uuid::from_u128(1),
            app_id: Some(Uuid::from_u128(2)),
            kind: "k".into(),
            title: "t".into(),
            body: Some("b".into()),
            link: Some("/l".into()),
            email_subject: Some("s".into()),
            email_html: Some("<p>h</p>".into()),
            email_text: Some("x".into()),
        };
        assert_eq!(
            message(&c),
            InboxMessage {
                id: c.id,
                app_id: c.app_id,
                kind: "k".into(),
                title: "t".into(),
                body: Some("b".into()),
                link: Some("/l".into()),
                email_subject: Some("s".into()),
                email_html: Some("<p>h</p>".into()),
                email_text: Some("x".into()),
            }
        );
    }
}
