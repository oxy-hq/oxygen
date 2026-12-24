//! A delivered message's parts, written to the app environment's own storage
//! silo under `mail/<id>/` (§3, §4 step 6), where the function reads them with
//! `ctx.storage`. [`plan`] decides what is written and what is skipped (pure);
//! [`store`] checks the quota and writes.
//!
//! The keys in the function's input are the silo's **full** keys, as
//! `ctx.storage.put` hands them back: `ctx.storage.get` takes no other.

use oxy_custom_apps::storage::{
    INLINE_BLOB_MAX_BYTES, PutOptions, RetentionPolicy, environment_limits::SiloMeter, quota,
};
use oxy_shared::custom_apps_planes::storage::{Silo, StorageError};
use sea_orm::DatabaseConnection;

use super::attachment_risk;
use super::input::{SkippedPart, StoredAttachment, StoredPart, attachment_key, html_key, text_key};
use super::parse::{ParsedAttachment, ParsedMail};
use super::resolve::Resolved;

/// Why a message was not stored.
#[derive(Debug)]
pub(super) enum StoreError {
    /// The app's storage is over its limit.
    Full,
    Failed(String),
}

/// One object to write.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Write {
    /// App-relative, as `ctx.storage.put` takes it.
    pub pathname: String,
    pub bytes: Vec<u8>,
    pub content_type: String,
    /// The sender's own name for an attachment, which its key cannot say.
    pub name: Option<String>,
}

/// What a message becomes in storage.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Plan {
    pub writes: Vec<Write>,
    pub text: Option<StoredPart>,
    pub html: Option<StoredPart>,
    pub attachments: Vec<StoredAttachment>,
    pub skipped: Vec<SkippedPart>,
}

const TOO_LARGE: &str = "too_large";
const TOO_MANY: &str = "too_many";

/// The most attachments one message stores. Every one after the 50th is listed
/// in `skipped` with reason `too_many`, so a message of thousands of tiny parts
/// cannot make thousands of writes or a huge function input.
pub(super) const MAX_ATTACHMENTS: usize = 50;

/// What to write for `parsed` as mail `id` in `silo`: a part over the
/// single-object limit (`too_large`), past the 50th attachment (`too_many`), or
/// that [`attachment_risk`] refuses is skipped, named and sized, never cut.
pub(super) fn plan(silo: &Silo, id: &str, parsed: &ParsedMail) -> Plan {
    let mut plan = Plan::default();
    for (body, relative, content_type, name) in [
        (
            &parsed.text,
            text_key(id),
            "text/plain; charset=utf-8",
            "body.txt",
        ),
        (
            &parsed.html,
            html_key(id),
            "text/html; charset=utf-8",
            "body.html",
        ),
    ] {
        let Some(body) = body else { continue };
        let Some(bytes) = body.bytes.clone() else {
            plan.skipped.push(SkippedPart {
                name: name.to_string(),
                content_type: content_type.to_string(),
                size: body.size,
                reason: TOO_LARGE,
            });
            continue;
        };
        let stored = StoredPart {
            key: silo.key(&relative),
            size: body.size,
        };
        if name == "body.txt" {
            plan.text = Some(stored);
        } else {
            plan.html = Some(stored);
        }
        plan.writes.push(Write {
            pathname: relative,
            bytes,
            content_type: content_type.to_string(),
            name: None,
        });
    }
    for (n, attachment) in parsed.attachments.iter().enumerate() {
        let bytes = match admitted(n, attachment) {
            Ok(bytes) => bytes.to_vec(),
            Err(reason) => {
                plan.skipped.push(SkippedPart {
                    name: attachment.name.clone(),
                    content_type: attachment.content_type.clone(),
                    size: attachment.size,
                    reason,
                });
                continue;
            }
        };
        let relative = attachment_key(id, n + 1, &attachment.name);
        plan.attachments.push(StoredAttachment {
            key: silo.key(&relative),
            name: attachment.name.clone(),
            content_type: attachment.content_type.clone(),
            size: attachment.size,
        });
        plan.writes.push(Write {
            pathname: relative,
            bytes,
            content_type: attachment.content_type.clone(),
            name: Some(attachment.name.clone()),
        });
    }
    plan
}

/// The bytes to store of the `n`th attachment (from 0), or why it is skipped.
pub(super) fn admitted(n: usize, attachment: &ParsedAttachment) -> Result<&[u8], &'static str> {
    if n >= MAX_ATTACHMENTS {
        return Err(TOO_MANY);
    }
    let bytes = attachment.bytes.as_deref().ok_or(TOO_LARGE)?;
    match attachment_risk::refusal(&attachment.name, bytes) {
        Some(reason) => Err(reason),
        None => Ok(bytes),
    }
}

/// The most one part is stored at: the storage plane's single-object limit.
pub(super) const MAX_PART_BYTES: usize = INLINE_BLOB_MAX_BYTES;

/// Write `parsed` as mail `id` into `target`'s silo, after the quota admits it.
/// An overwrite is allowed: a retried delivery of the same id rewrites the
/// same keys. `retention` is the build's own policy.
pub(super) async fn store(
    db: &DatabaseConnection,
    target: &Resolved,
    (id, parsed): (&str, &ParsedMail),
    retention: &RetentionPolicy,
) -> Result<Plan, StoreError> {
    let silo = Silo::for_environment(target.app.id, &target.environment);
    let plan = plan(&silo, id, parsed);
    let incoming: u64 = plan.writes.iter().map(|w| w.bytes.len() as u64).sum();
    let admitted = if silo.is_production() {
        quota::check_write_allowed(db, target.app.org_id, incoming).await
    } else {
        SiloMeter::default().admit(&silo, incoming).await
    };
    match admitted {
        Ok(()) => {}
        Err(StorageError::TooLarge(_)) => return Err(StoreError::Full),
        Err(e) => return Err(StoreError::Failed(e.to_string())),
    }
    for write in &plan.writes {
        let options = PutOptions {
            content_type: Some(write.content_type.clone()),
            allow_overwrite: true,
            name: write.name.clone(),
            ..PutOptions::default()
        };
        oxy_custom_apps::storage::put(
            &silo,
            &write.pathname,
            write.bytes.clone(),
            options,
            retention,
        )
        .await
        .map_err(|e| StoreError::Failed(e.to_string()))?;
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::super::parse::Body;
    use super::*;

    fn silo() -> Silo {
        Silo::production(Uuid::from_u128(1))
    }

    fn mail() -> ParsedMail {
        ParsedMail {
            from: Some("a@b.test".into()),
            from_name: None,
            ambiguous_from: false,
            auto_submitted: false,
            subject: "s".into(),
            text: Some(Body {
                size: 2,
                bytes: Some(b"hi".to_vec()),
            }),
            html: None,
            attachments: vec![
                ParsedAttachment {
                    name: "a b.pdf".into(),
                    content_type: "application/pdf".into(),
                    size: 3,
                    bytes: Some(b"pdf".to_vec()),
                },
                ParsedAttachment {
                    name: "v.mov".into(),
                    content_type: "video/quicktime".into(),
                    size: 9_000_000,
                    bytes: None,
                },
                ParsedAttachment {
                    name: "c.png".into(),
                    content_type: "image/png".into(),
                    size: 1,
                    bytes: Some(vec![1]),
                },
            ],
        }
    }

    #[test]
    fn parts_are_written_under_the_mail_id_and_full_keys_are_handed_over() {
        let silo = silo();
        let plan = plan(&silo, "m_1", &mail());
        let paths: Vec<&str> = plan.writes.iter().map(|w| w.pathname.as_str()).collect();
        assert_eq!(
            paths,
            [
                "mail/m_1/body.txt",
                "mail/m_1/1-a_b.pdf",
                "mail/m_1/3-c.png"
            ]
        );
        assert_eq!(plan.text.unwrap().key, silo.key("mail/m_1/body.txt"));
        assert!(plan.html.is_none());
        assert_eq!(plan.attachments.len(), 2);
        assert_eq!(plan.attachments[0].key, silo.key("mail/m_1/1-a_b.pdf"));
        assert_eq!(
            plan.attachments[0].name, "a b.pdf",
            "the name shown is the sender's"
        );
        let names: Vec<Option<&str>> = plan.writes.iter().map(|w| w.name.as_deref()).collect();
        assert_eq!(names, [None, Some("a b.pdf"), Some("c.png")]);
    }

    #[test]
    fn an_oversized_part_is_skipped_by_name_and_its_number_is_kept() {
        let plan = plan(&silo(), "m_1", &mail());
        assert_eq!(
            plan.skipped,
            vec![SkippedPart {
                name: "v.mov".into(),
                content_type: "video/quicktime".into(),
                size: 9_000_000,
                reason: "too_large",
            }]
        );
        // the number counts the skipped part too, so a key never moves when a
        // limit changes
        assert!(plan.writes.iter().any(|w| w.pathname == "mail/m_1/3-c.png"));
    }

    #[test]
    fn a_program_is_skipped_and_the_rest_of_the_message_is_not() {
        let mut parsed = mail();
        parsed.attachments[0].name = "invoice.exe".into();
        let plan = plan(&silo(), "m_1", &parsed);
        assert_eq!(plan.skipped[0].name, "invoice.exe");
        assert_eq!(plan.skipped[0].reason, "blocked_type");
        assert!(plan.text.is_some());
        assert_eq!(plan.attachments.len(), 1);
        assert_eq!(plan.attachments[0].name, "c.png");
    }

    #[test]
    fn an_oversized_body_is_skipped_as_a_body() {
        let mut parsed = mail();
        parsed.text = Some(Body {
            size: 7_000_000,
            bytes: None,
        });
        let plan = plan(&silo(), "m_1", &parsed);
        assert!(plan.text.is_none());
        assert_eq!(plan.skipped[0].name, "body.txt");
        assert_eq!(plan.skipped[0].reason, "too_large");
    }

    #[test]
    fn attachments_past_the_fiftieth_are_skipped_as_too_many() {
        let mut parsed = mail();
        parsed.attachments = (0..52)
            .map(|i| ParsedAttachment {
                name: format!("f{i}.txt"),
                content_type: "text/plain".into(),
                size: 1,
                bytes: Some(vec![b'x']),
            })
            .collect();
        let plan = plan(&silo(), "m_1", &parsed);
        assert_eq!(plan.attachments.len(), 50);
        assert_eq!(plan.writes.len(), 51, "the text body and 50 parts");
        let skipped: Vec<(&str, &str)> = plan
            .skipped
            .iter()
            .map(|s| (s.name.as_str(), s.reason))
            .collect();
        assert_eq!(skipped, [("f50.txt", "too_many"), ("f51.txt", "too_many")]);
    }
}
