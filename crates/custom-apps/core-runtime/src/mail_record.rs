//! What is remembered of a message once it was handled: the console's mail list
//! reads it (`oxy_custom_apps::storage::mail_log` keeps it, as bytes), the
//! intake writes it.
//!
//! Who wrote, the subject, and the names of the files; never the body, which
//! stays where the function reads it. Every field a later version may add must
//! default: an older record, and an older server, still read each other.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::mail_intake::{HeldMail, Verdicts};

/// One message, as the log holds it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MailRecord {
    pub id: String,
    pub from: Option<String>,
    pub from_name: Option<String>,
    pub subject: String,
    pub received_at: DateTime<Utc>,
    pub to: String,
    pub verdicts: Verdicts,
    /// A staff test delivery.
    pub test: bool,
    /// The raw message's size in bytes.
    pub size: u64,
    /// Every attachment there was, however many are listed below.
    pub attachment_count: usize,
    pub attachments: Vec<MailPart>,
    /// Why it was held or rejected, as the route answered it. Text and not the
    /// enum, so a reason this version does not know is still shown.
    #[serde(default)]
    pub reason: Option<String>,
    /// The function it was handed to.
    #[serde(default)]
    pub function: Option<String>,
    /// The runs it started, oldest first.
    #[serde(default)]
    pub run_ids: Vec<String>,
    /// What the function was given: running it again gives it the same.
    #[serde(default)]
    pub input: Option<Value>,
}

impl MailRecord {
    /// A held message's record, from what the held store keeps of it: mail held
    /// before there was a log has no other.
    pub fn of_held(held: HeldMail) -> Self {
        Self {
            reason: Some(held.reason.as_str().to_string()),
            id: held.id,
            from: held.from,
            from_name: held.from_name,
            subject: held.subject,
            received_at: held.received_at,
            to: held.to,
            verdicts: held.verdicts,
            test: held.test,
            size: held.size,
            attachment_count: held.attachment_count,
            attachments: Vec::new(),
            function: None,
            run_ids: Vec::new(),
            input: None,
        }
    }
}

/// One attachment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailPart {
    /// Its place in the message, from 1.
    pub n: usize,
    pub name: String,
    pub content_type: String,
    pub size: u64,
    /// Where the app's storage holds it, once it was delivered.
    #[serde(default)]
    pub key: Option<String>,
    /// Why it is given to nobody: the intake's `skipped` reasons, and
    /// `not_scanned`.
    #[serde(default)]
    pub blocked: Option<String>,
}

/// A message opened by a person.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenedMail {
    pub record: MailRecord,
    /// The body as text. Mail with only an HTML body is converted: nothing here
    /// is markup, and a caller must not treat it as any.
    pub text: Option<String>,
    /// The text went on past what is given.
    pub text_cut: bool,
    /// The message is still there to read.
    pub kept: bool,
}

/// One attachment's bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_without_the_newer_fields_and_with_unknown_ones_still_reads() {
        let record: MailRecord = serde_json::from_value(serde_json::json!({
            "id": "m_1", "from": null, "from_name": null, "subject": "s",
            "received_at": "2026-12-23T00:00:00Z", "to": "a@b.test",
            "verdicts": Verdicts::default(), "test": false, "size": 1,
            "attachment_count": 1,
            "attachments": [{ "n": 1, "name": "a.pdf", "content_type": "application/pdf", "size": 1 }],
            "from_a_later_version": true
        }))
        .expect("reads");
        assert_eq!((record.reason, record.input), (None, None));
        assert!(record.run_ids.is_empty());
        assert_eq!(record.attachments[0].blocked, None);
    }
}
