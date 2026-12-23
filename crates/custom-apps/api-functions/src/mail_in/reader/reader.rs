//! One batch of queue messages, handled (spec §10, the one pass).
//!
//! Per message: read the notice, refuse one that names another bucket or a key
//! outside `raw/`, read the raw object, run each in-domain recipient through the
//! intake, and, when every recipient ended in an outcome that will not change,
//! delete the object and then the queue message. Any other failure deletes
//! nothing: the queue shows the message again after its visibility timeout,
//! and after five receives it goes to the dead-letter queue with its object
//! still in the bucket.
//!
//! Logs carry ids, counts and outcome names. Never a subject, an address or
//! any of the message.

use std::collections::BTreeSet;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use futures::FutureExt as _;
use oxy_custom_apps::storage::held_mail::MAX_HELD_BYTES;
use oxy_custom_apps_runtime::mail_intake::{
    MailError, MailIntake, MailOutcome, MailRequest, MailTarget,
};
use sea_orm::DatabaseConnection;

use super::super::metrics;
use super::notice::{self, Notice};
use super::source::{MailSource, ObjectRead, QueueMessage, SourceError};

/// What the reader is bound to.
#[derive(Debug, Clone)]
pub struct ReaderConfig {
    /// `OXY_MAIL_IN_BUCKET`: the one bucket a notice may name.
    pub bucket: String,
    /// `OXY_MAIL_IN_DOMAIN`, lower-case: the recipients that are ours.
    pub domain: String,
}

pub struct MailReader {
    source: Arc<dyn MailSource>,
    intake: Arc<dyn MailIntake>,
    config: ReaderConfig,
}

/// What a batch came to.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BatchReport {
    /// Queue messages deleted: finished, refused or already handled.
    pub deleted: usize,
    /// Queue messages left for the queue to show again.
    pub kept: usize,
}

#[derive(Debug, thiserror::Error)]
enum ReadError {
    #[error(transparent)]
    Source(#[from] SourceError),
    #[error(transparent)]
    Intake(#[from] MailError),
    /// A notice that may be mail but cannot be read: kept, not deleted.
    #[error(transparent)]
    Notice(#[from] notice::NoticeError),
}

impl MailReader {
    pub fn new(
        source: Arc<dyn MailSource>,
        intake: Arc<dyn MailIntake>,
        config: ReaderConfig,
    ) -> Self {
        Self {
            source,
            intake,
            config,
        }
    }

    /// One long poll of the queue.
    pub async fn receive(&self) -> Result<Vec<QueueMessage>, SourceError> {
        self.source.receive().await
    }

    /// Handle each message of a batch, one at a time. A failure on one leaves
    /// that message on the queue and goes on to the next.
    pub async fn handle_batch(
        &self,
        db: &DatabaseConnection,
        batch: &[QueueMessage],
    ) -> BatchReport {
        let mut report = BatchReport::default();
        for message in batch {
            // A message is a stranger's bytes: one that panics the parser must
            // cost that message, not the loop every other app's mail is read by.
            let handled = AssertUnwindSafe(self.handle(db, message)).catch_unwind();
            let result = match handled.await {
                Ok(Ok(())) => "handled",
                Ok(Err(why)) => {
                    tracing::warn!(error = %why, "mail in: left on the queue, it will come back");
                    "kept"
                }
                Err(_) => {
                    tracing::error!("mail in: reading a message panicked; left on the queue");
                    "panicked"
                }
            };
            metrics::reader(result);
            match result {
                "handled" => report.deleted += 1,
                _ => report.kept += 1,
            }
        }
        report
    }

    /// `Ok` once the queue message is deleted.
    async fn handle(
        &self,
        db: &DatabaseConnection,
        message: &QueueMessage,
    ) -> Result<(), ReadError> {
        let notice = match notice::parse(&message.body) {
            Ok(notice) => notice,
            Err(why) if why.is_certainly_not_mail() => {
                tracing::info!(?why, "mail in: not inbound mail; deleted unread");
                return Ok(self.source.delete_message(&message.receipt).await?);
            }
            // May be a real message: keep it, so the queue shows it again and
            // after five receives it is in the dead-letter queue with its object.
            Err(why) => return Err(why.into()),
        };
        if !notice::is_readable(&notice, &self.config.bucket) {
            tracing::warn!(
                message_id = %notice.message_id,
                "mail in: a notice names another bucket or a key outside raw/; deleted, nothing read"
            );
            return Ok(self.source.delete_message(&message.receipt).await?);
        }
        let raw = match self.source.get_object(&notice.key, MAX_HELD_BYTES).await? {
            ObjectRead::Bytes(raw) => raw,
            ObjectRead::Missing => {
                tracing::info!(message_id = %notice.message_id, "mail in: object gone, handled before; deleted");
                return Ok(self.source.delete_message(&message.receipt).await?);
            }
            ObjectRead::TooLarge => {
                tracing::warn!(message_id = %notice.message_id, "mail in: over the size limit, unreadable; deleted");
                metrics::outcome(&MailOutcome::Unreadable);
                return self.finish(&notice, &message.receipt).await;
            }
        };
        let outcomes = self.deliver(db, &notice, &raw).await?;
        let labels: Vec<&str> = outcomes.iter().map(MailOutcome::label).collect();
        tracing::info!(message_id = %notice.message_id, outcomes = ?labels, "mail in: handled");
        if outcomes.iter().all(is_terminal) {
            return self.finish(&notice, &message.receipt).await;
        }
        Err(ReadError::Intake(MailError::Failed(
            "an outcome that is not final".into(),
        )))
    }

    /// Every in-domain recipient through the intake, as its own delivery.
    async fn deliver(
        &self,
        db: &DatabaseConnection,
        notice: &Notice,
        raw: &[u8],
    ) -> Result<Vec<MailOutcome>, MailError> {
        // An address is one address however it is written: two spellings in one
        // message are one delivery.
        let recipients: BTreeSet<String> = notice
            .recipients
            .iter()
            .filter(|r| notice::is_on_domain(r, &self.config.domain))
            .map(|r| r.trim().to_ascii_lowercase())
            .collect();
        let mut outcomes = Vec::new();
        for recipient in recipients {
            let source_id = format!("{}:{recipient}", notice.message_id);
            let request = MailRequest {
                target: MailTarget::Address(recipient),
                raw,
                verdicts: notice.verdicts,
                source_id: Some(&source_id),
                received_at: notice.received_at,
                test: false,
                released_by: None,
                hold_when_paused: true,
            };
            outcomes.push(self.intake.receive(db, request).await?);
        }
        Ok(outcomes)
    }

    /// The raw object first, then the queue message: a failure between them
    /// leaves a notice whose object is gone, which the next receive deletes.
    async fn finish(&self, notice: &Notice, receipt: &str) -> Result<(), ReadError> {
        self.source.delete_object(&notice.key).await?;
        Ok(self.source.delete_message(receipt).await?)
    }
}

/// An outcome that will not change by trying again. `Paused` is the one that
/// might; the reader asks for it held, so it does not arise here.
fn is_terminal(outcome: &MailOutcome) -> bool {
    !matches!(outcome, MailOutcome::Paused)
}
