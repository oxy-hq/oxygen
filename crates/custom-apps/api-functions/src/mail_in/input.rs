//! What a delivered message looks like to the function (§3): the mail id, the
//! storage keys its parts are written under, and the input JSON the run gets.
//! Pure. No message content goes on the queued task: the function reads the
//! body and attachments from storage by the keys named here.

use chrono::{DateTime, Utc};
use oxy_custom_apps_runtime::mail_intake::Verdicts;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// The longest subject carried in the input; the full one is in the stored
/// message's own headers.
pub(crate) const SUBJECT_MAX_CHARS: usize = 300;

/// The longest attachment file name kept in a storage key.
const SAFE_NAME_MAX: usize = 80;

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// The mail id: `m_` and 26 characters of Crockford base32, the 48-bit
/// millisecond time of `received_at` (so ids sort by arrival) then 80 bits that
/// are a hash of the source's own id when it has one (the same message
/// delivered twice is the same id, and so one run) or random for a test.
pub(crate) fn mail_id(source_id: Option<&str>, received_at: DateTime<Utc>) -> String {
    let millis = (received_at.timestamp_millis().max(0) as u64) & ((1 << 48) - 1);
    let mut entropy = [0u8; 10];
    match source_id {
        Some(source) => entropy.copy_from_slice(&Sha256::digest(source.as_bytes())[..10]),
        None => entropy.copy_from_slice(&Uuid::new_v4().as_bytes()[..10]),
    }
    let low = entropy.iter().fold(0u128, |n, b| (n << 8) | u128::from(*b));
    let n = (u128::from(millis) << 80) | low;
    let mut id = String::with_capacity(28);
    id.push_str("m_");
    for i in (0..26).rev() {
        id.push(char::from(CROCKFORD[((n >> (5 * i)) & 31) as usize]));
    }
    id
}

/// A file name reduced to `[A-Za-z0-9._-]`, anything else `_`, at most 80
/// characters. Never empty.
pub(crate) fn safe_name(name: &str) -> String {
    let mut safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if safe.len() > SAFE_NAME_MAX {
        // Cut the stem, keep a short extension, so the type still reads.
        let ext = safe
            .rfind('.')
            .filter(|dot| safe.len() - dot <= 12)
            .map(|dot| safe[dot..].to_string())
            .unwrap_or_default();
        safe.truncate(SAFE_NAME_MAX - ext.len());
        safe.push_str(&ext);
    }
    if safe.is_empty() {
        safe.push_str("file");
    }
    safe
}

/// `mail/<id>/body.txt`.
pub(crate) fn text_key(id: &str) -> String {
    format!("mail/{id}/body.txt")
}

/// `mail/<id>/body.html`.
pub(crate) fn html_key(id: &str) -> String {
    format!("mail/{id}/body.html")
}

/// `mail/<id>/<n>-<safe name>`, `n` counting from 1.
pub(crate) fn attachment_key(id: &str, n: usize, name: &str) -> String {
    format!("mail/{id}/{n}-{}", safe_name(name))
}

/// A stored body part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredPart {
    pub key: String,
    pub size: u64,
}

/// A stored attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredAttachment {
    pub key: String,
    pub name: String,
    pub content_type: String,
    pub size: u64,
}

/// A part that was not stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SkippedPart {
    pub name: String,
    pub content_type: String,
    pub size: u64,
    pub reason: &'static str,
}

/// Everything the function's input says about one delivery.
#[derive(Debug, Clone)]
pub(crate) struct MailInput {
    pub id: String,
    pub to: String,
    pub from: Option<String>,
    pub from_name: Option<String>,
    pub subject: String,
    pub received_at: DateTime<Utc>,
    pub text: Option<StoredPart>,
    pub html: Option<StoredPart>,
    pub attachments: Vec<StoredAttachment>,
    pub skipped: Vec<SkippedPart>,
    pub verdicts: Verdicts,
    pub auto_submitted: bool,
    pub test: bool,
    pub released_by: Option<Uuid>,
}

/// The input JSON of the run: `_trigger: "mail"` and the `mail` object.
pub(crate) fn function_input(mail: &MailInput) -> Value {
    let part = |p: &Option<StoredPart>| match p {
        Some(p) => json!({ "key": p.key, "size": p.size }),
        None => Value::Null,
    };
    json!({
        "_trigger": "mail",
        "mail": {
            "id": mail.id,
            "to": mail.to,
            "from": mail.from,
            "fromName": mail.from_name,
            "subject": mail.subject.chars().take(SUBJECT_MAX_CHARS).collect::<String>(),
            "receivedAt": mail.received_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "text": part(&mail.text),
            "html": part(&mail.html),
            "attachments": mail.attachments.iter().map(|a| json!({
                "key": a.key, "name": a.name, "contentType": a.content_type, "size": a.size,
            })).collect::<Vec<_>>(),
            "skipped": mail.skipped.iter().map(|s| json!({
                "name": s.name, "contentType": s.content_type, "size": s.size, "reason": s.reason,
            })).collect::<Vec<_>>(),
            "verdicts": mail.verdicts,
            "autoSubmitted": mail.auto_submitted,
            "test": mail.test,
            "releasedBy": mail.released_by.map(|id| id.to_string()),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_custom_apps_runtime::mail_intake::Verdict;

    fn at(ms: i64) -> DateTime<Utc> {
        DateTime::from_timestamp_millis(ms).unwrap()
    }

    #[test]
    fn a_source_id_always_makes_the_same_mail_id() {
        let a = mail_id(Some("ses-message-1"), at(1_800_000_000_000));
        let b = mail_id(Some("ses-message-1"), at(1_800_000_000_000));
        let c = mail_id(Some("ses-message-2"), at(1_800_000_000_000));
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(a.starts_with("m_"), "{a}");
        assert_eq!(a.len(), 2 + 26, "{a}");
        assert!(a[2..].bytes().all(|b| CROCKFORD.contains(&b)), "{a}");
    }

    #[test]
    fn a_test_delivery_makes_a_new_id_each_time() {
        assert_ne!(
            mail_id(None, at(1_800_000_000_000)),
            mail_id(None, at(1_800_000_000_000))
        );
    }

    #[test]
    fn ids_sort_by_arrival() {
        let earlier = mail_id(Some("x"), at(1_800_000_000_000));
        let later = mail_id(Some("x"), at(1_800_000_001_000));
        assert!(earlier < later, "{earlier} {later}");
    }

    /// The held-mail expiry reads a message's age off its id: it must read
    /// back the time `mail_id` put there.
    #[test]
    fn a_mail_id_says_when_it_was_made_to_the_expiry_sweep() {
        let millis = 1_800_000_000_123;
        for source in [Some("ses:acme@in.example.com"), None] {
            let id = mail_id(source, at(millis));
            assert_eq!(
                oxy_custom_apps::storage::held_mail::id_millis(&id),
                Some(millis),
                "{id}"
            );
        }
    }

    #[test]
    fn a_mail_id_is_a_valid_held_mail_id() {
        assert!(oxy_custom_apps::storage::held_mail::is_mail_id(&mail_id(
            Some("x"),
            at(1_800_000_000_000)
        )));
    }

    #[test]
    fn a_file_name_is_made_safe() {
        for (name, safe) in [
            ("invoice.pdf", "invoice.pdf"),
            ("Q3 report (final).xlsx", "Q3_report__final_.xlsx"),
            ("../../etc/passwd", ".._.._etc_passwd"),
            ("naïve.txt", "na_ve.txt"),
            ("a/b\\c", "a_b_c"),
            ("", "file"),
        ] {
            assert_eq!(safe_name(name), safe, "{name:?}");
        }
        let long = safe_name(&"x".repeat(200));
        assert_eq!(long.len(), 80);
        // keeps the extension when it must cut
        let cut = safe_name(&format!("{}.pdf", "y".repeat(200)));
        assert_eq!(cut.len(), 80);
        assert!(cut.ends_with(".pdf"), "{cut}");
        // A key is `<n>-<name>`, so a leading dot never makes a hidden file or a `..` segment.
        assert_eq!(attachment_key("m_1", 1, ".."), "mail/m_1/1-..");
    }

    #[test]
    fn keys_follow_the_layout() {
        assert_eq!(text_key("m_1"), "mail/m_1/body.txt");
        assert_eq!(html_key("m_1"), "mail/m_1/body.html");
        assert_eq!(attachment_key("m_1", 1, "a b.pdf"), "mail/m_1/1-a_b.pdf");
        assert_eq!(attachment_key("m_1", 12, "c.png"), "mail/m_1/12-c.png");
    }

    fn input() -> MailInput {
        MailInput {
            id: "m_01".into(),
            to: "acme--ap@mail.oxy.test".into(),
            from: Some("pat@costco.com".into()),
            from_name: Some("Pat".into()),
            subject: "Invoice".into(),
            received_at: at(1_800_000_000_000),
            text: Some(StoredPart {
                key: "mail/m_01/body.txt".into(),
                size: 5,
            }),
            html: None,
            attachments: vec![StoredAttachment {
                key: "mail/m_01/1-a.pdf".into(),
                name: "a.pdf".into(),
                content_type: "application/pdf".into(),
                size: 9,
            }],
            skipped: vec![SkippedPart {
                name: "v.mov".into(),
                content_type: "video/quicktime".into(),
                size: 9_000_000,
                reason: "too_large",
            }],
            verdicts: Verdicts {
                spam: Verdict::Pass,
                ..Verdicts::default()
            },
            auto_submitted: true,
            test: false,
            released_by: None,
        }
    }

    #[test]
    fn the_input_is_the_documented_shape() {
        let v = function_input(&input());
        assert_eq!(v["_trigger"], "mail");
        let m = &v["mail"];
        assert_eq!(m["id"], "m_01");
        assert_eq!(m["to"], "acme--ap@mail.oxy.test");
        assert_eq!(m["from"], "pat@costco.com");
        assert_eq!(m["fromName"], "Pat");
        assert_eq!(m["subject"], "Invoice");
        assert_eq!(m["receivedAt"], "2027-01-15T08:00:00.000Z");
        assert_eq!(m["text"], json!({ "key": "mail/m_01/body.txt", "size": 5 }));
        assert_eq!(m["html"], Value::Null);
        assert_eq!(
            m["attachments"],
            json!([{ "key": "mail/m_01/1-a.pdf", "name": "a.pdf", "contentType": "application/pdf", "size": 9 }])
        );
        assert_eq!(
            m["skipped"],
            json!([{ "name": "v.mov", "contentType": "video/quicktime", "size": 9_000_000, "reason": "too_large" }])
        );
        assert_eq!(m["verdicts"]["spam"], "pass");
        assert_eq!(m["verdicts"]["virus"], "not_checked");
        assert_eq!(m["autoSubmitted"], true);
        assert_eq!(m["test"], false);
        assert_eq!(m["releasedBy"], Value::Null);
    }

    #[test]
    fn a_long_subject_is_cut_and_a_release_is_named() {
        let mut mail = input();
        mail.subject = "é".repeat(400);
        mail.released_by = Some(Uuid::from_u128(7));
        mail.test = true;
        let v = function_input(&mail);
        assert_eq!(v["mail"]["subject"].as_str().unwrap().chars().count(), 300);
        assert_eq!(v["mail"]["releasedBy"], Uuid::from_u128(7).to_string());
        assert_eq!(v["mail"]["test"], true);
    }
}
