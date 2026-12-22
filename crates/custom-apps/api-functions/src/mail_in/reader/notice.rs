//! A queue message's body, read: the SNS envelope and the SES notification in
//! it. Pure, so a table of bodies is the whole contract.
//!
//! SES publishes a `Received` notification for the S3 action, with the fields
//! below (the AWS documentation's "Amazon SES notification contents for
//! receiving"); SNS wraps it as the string `Message` of a `Notification`
//! envelope, because the queue's subscription is not raw delivery. Only the
//! fields used are read; every other is ignored.

use chrono::{DateTime, Utc};
use oxy_custom_apps_runtime::mail_intake::{Verdict, Verdicts};
use serde::Deserialize;

/// What a notice says about one received message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Notice {
    /// SES's id for the message (`mail.messageId`).
    pub message_id: String,
    /// When SES received it (`mail.timestamp`): the same on every delivery of
    /// the notice, so the mail id is.
    pub received_at: DateTime<Utc>,
    pub recipients: Vec<String>,
    pub verdicts: Verdicts,
    /// Where SES stored the raw message (`receipt.action`).
    pub bucket: String,
    pub key: String,
}

/// Why a body is not a usable notice.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(super) enum NoticeError {
    /// Not JSON, or not the envelope. Certainly not mail.
    #[error("the body is not an SNS envelope")]
    NotAnEnvelope,
    /// An envelope of another kind (a subscription confirmation). Certainly
    /// not mail.
    #[error("the envelope is not a Notification")]
    NotANotification,
    /// An SES notification whose `notificationType` is something other than
    /// `Received` (a bounce, a complaint). Certainly not inbound mail.
    #[error("the notification is not a Received one")]
    OtherNotification,
    /// The notice may well be mail but the reader cannot read a field it
    /// needs: missing, malformed, or an inner message that is not an SES
    /// notification. Never deleted: it is kept for a person to look at.
    #[error("the notice is unreadable at {0}")]
    Missing(&'static str),
}

impl NoticeError {
    /// Whether the body is certainly not inbound mail, so deleting it unread
    /// loses nothing. Anything else may be a real message and is kept.
    pub(super) fn is_certainly_not_mail(&self) -> bool {
        !matches!(self, Self::Missing(_))
    }
}

#[derive(Deserialize)]
struct Envelope {
    #[serde(rename = "Type")]
    kind: Option<String>,
    #[serde(rename = "Message")]
    message: Option<String>,
}

#[derive(Deserialize)]
struct Ses {
    #[serde(rename = "notificationType")]
    notification_type: Option<String>,
    mail: Option<SesMail>,
    receipt: Option<SesReceipt>,
}

#[derive(Deserialize)]
struct SesMail {
    #[serde(rename = "messageId")]
    message_id: Option<String>,
    timestamp: Option<String>,
}

#[derive(Deserialize)]
struct SesReceipt {
    recipients: Option<Vec<String>>,
    #[serde(rename = "spfVerdict")]
    spf: Option<SesVerdict>,
    #[serde(rename = "dkimVerdict")]
    dkim: Option<SesVerdict>,
    #[serde(rename = "dmarcVerdict")]
    dmarc: Option<SesVerdict>,
    #[serde(rename = "spamVerdict")]
    spam: Option<SesVerdict>,
    #[serde(rename = "virusVerdict")]
    virus: Option<SesVerdict>,
    action: Option<SesAction>,
}

#[derive(Deserialize)]
struct SesVerdict {
    status: Option<String>,
}

#[derive(Deserialize)]
struct SesAction {
    #[serde(rename = "bucketName")]
    bucket: Option<String>,
    #[serde(rename = "objectKey")]
    key: Option<String>,
}

/// Read a queue message body.
pub(super) fn parse(body: &str) -> Result<Notice, NoticeError> {
    let message = inner_message(body)?;
    let ses: Ses = serde_json::from_str(&message).map_err(|_| NoticeError::Missing("Message"))?;
    match ses.notification_type.as_deref() {
        Some("Received") => notice_of(ses),
        Some(_) => Err(NoticeError::OtherNotification),
        None => Err(NoticeError::Missing("notificationType")),
    }
}

/// The SES notification's text, out of the SNS envelope.
fn inner_message(body: &str) -> Result<String, NoticeError> {
    let envelope: Envelope = serde_json::from_str(body).map_err(|_| NoticeError::NotAnEnvelope)?;
    if envelope.kind.as_deref() != Some("Notification") {
        return Err(NoticeError::NotANotification);
    }
    envelope.message.ok_or(NoticeError::Missing("Message"))
}

fn notice_of(ses: Ses) -> Result<Notice, NoticeError> {
    let mail = ses.mail.ok_or(NoticeError::Missing("mail"))?;
    let receipt = ses.receipt.ok_or(NoticeError::Missing("receipt"))?;
    let (bucket, key) = location_of(receipt.action.as_ref())?;
    Ok(Notice {
        message_id: non_empty(mail.message_id, "mail.messageId")?,
        received_at: received_at(mail.timestamp.as_deref())?,
        verdicts: verdicts_of(&receipt),
        recipients: receipt
            .recipients
            .ok_or(NoticeError::Missing("receipt.recipients"))?,
        bucket,
        key,
    })
}

fn received_at(timestamp: Option<&str>) -> Result<DateTime<Utc>, NoticeError> {
    timestamp
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.with_timezone(&Utc))
        .ok_or(NoticeError::Missing("mail.timestamp"))
}

/// Where SES stored the raw message: `(bucket, key)`.
fn location_of(action: Option<&SesAction>) -> Result<(String, String), NoticeError> {
    let action = action.ok_or(NoticeError::Missing("receipt.action"))?;
    Ok((
        non_empty(action.bucket.clone(), "receipt.action.bucketName")?,
        non_empty(action.key.clone(), "receipt.action.objectKey")?,
    ))
}

fn verdicts_of(receipt: &SesReceipt) -> Verdicts {
    Verdicts {
        spf: verdict(receipt.spf.as_ref()),
        dkim: verdict(receipt.dkim.as_ref()),
        dmarc: verdict(receipt.dmarc.as_ref()),
        spam: verdict(receipt.spam.as_ref()),
        virus: verdict(receipt.virus.as_ref()),
    }
}

fn non_empty(value: Option<String>, field: &'static str) -> Result<String, NoticeError> {
    value
        .filter(|v| !v.trim().is_empty())
        .ok_or(NoticeError::Missing(field))
}

/// SES's status to ours: `PASS` and `FAIL` as they say, anything else
/// (`GRAY`, `PROCESSING_FAILED`) and a verdict SES did not give `gray`. Never
/// `not_checked`: that is a staff test delivery's, and the sender policy lets it
/// past the DMARC step, which real mail without a DMARC verdict must not get.
fn verdict(v: Option<&SesVerdict>) -> Verdict {
    match v.and_then(|v| v.status.as_deref()) {
        None => Verdict::Gray,
        Some("PASS") => Verdict::Pass,
        Some("FAIL") => Verdict::Fail,
        Some(_) => Verdict::Gray,
    }
}

/// Whether `recipient` is an address on `domain` (lower-case, no `@`).
pub(super) fn is_on_domain(recipient: &str, domain: &str) -> bool {
    recipient
        .trim()
        .rsplit_once('@')
        .is_some_and(|(_, d)| d.eq_ignore_ascii_case(domain))
}

/// Whether a notice may be read at all: it names the configured bucket and a
/// key under `raw/`. The reader never fetches from anywhere else.
pub(super) fn is_readable(notice: &Notice, bucket: &str) -> bool {
    notice.bucket == bucket && notice.key.starts_with("raw/") && notice.key.len() > "raw/".len()
}

#[cfg(test)]
#[path = "notice_tests.rs"]
pub(super) mod tests;
