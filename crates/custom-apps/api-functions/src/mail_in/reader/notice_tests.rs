use serde_json::{Value, json};

use super::*;

/// The SES notification of an S3 action, with the field names of the AWS
/// documentation ("Amazon SES notification contents for receiving"): two
/// recipients, one outside the mail domain.
pub(in crate::mail_in::reader) fn ses_notification() -> Value {
    json!({
        "notificationType": "Received",
        "mail": {
            "timestamp": "2026-12-22T10:00:01.936Z",
            "source": "sender@example.net",
            "messageId": "d6iitobk75ur44p8kdnnp7g2n800",
            "destination": ["acme--receipts@in.example.com", "someone@elsewhere.example"],
            "headersTruncated": false,
            "headers": [{ "name": "From", "value": "Sender <sender@example.net>" }],
            "commonHeaders": { "subject": "Fwd: receipt" }
        },
        "receipt": {
            "timestamp": "2026-12-22T10:00:01.936Z",
            "processingTimeMillis": 222,
            "recipients": ["acme--receipts@in.example.com", "someone@elsewhere.example"],
            "spamVerdict": { "status": "PASS" },
            "virusVerdict": { "status": "PASS" },
            "spfVerdict": { "status": "PASS" },
            "dkimVerdict": { "status": "GRAY" },
            "dmarcVerdict": { "status": "PROCESSING_FAILED" },
            "dmarcPolicy": "none",
            "action": {
                "type": "S3",
                "topicArn": "arn:aws:sns:us-west-2:123456789012:mail-in",
                "bucketName": "oxy-dev-mail-in",
                "objectKey": "raw/d6iitobk75ur44p8kdnnp7g2n800"
            }
        }
    })
}

/// The SNS envelope around a notification, as the queue receives it.
pub(in crate::mail_in::reader) fn envelope(message: &Value) -> String {
    json!({
        "Type": "Notification",
        "MessageId": "22b80b92-fdea-4c2c-8f9d-bdfb0c7bf324",
        "TopicArn": "arn:aws:sns:us-west-2:123456789012:mail-in",
        "Subject": "Amazon SES Email Receipt Notification",
        "Message": message.to_string(),
        "Timestamp": "2026-12-22T10:00:02.100Z",
        "SignatureVersion": "1"
    })
    .to_string()
}

#[test]
fn a_notification_is_read_into_what_the_reader_needs() {
    let notice = parse(&envelope(&ses_notification())).unwrap();
    assert_eq!(notice.message_id, "d6iitobk75ur44p8kdnnp7g2n800");
    assert_eq!(
        notice.received_at,
        "2026-12-22T10:00:01.936Z".parse::<DateTime<Utc>>().unwrap()
    );
    assert_eq!(
        notice.recipients,
        ["acme--receipts@in.example.com", "someone@elsewhere.example"]
    );
    assert_eq!(notice.bucket, "oxy-dev-mail-in");
    assert_eq!(notice.key, "raw/d6iitobk75ur44p8kdnnp7g2n800");
}

#[test]
fn each_ses_status_maps_to_a_verdict() {
    let notice = parse(&envelope(&ses_notification())).unwrap();
    assert_eq!(
        notice.verdicts,
        Verdicts {
            spf: Verdict::Pass,
            dkim: Verdict::Gray,
            // SES could not tell: gray, the same as GRAY.
            dmarc: Verdict::Gray,
            spam: Verdict::Pass,
            virus: Verdict::Pass,
        }
    );
    let mut failed = ses_notification();
    failed["receipt"]["virusVerdict"]["status"] = json!("FAIL");
    assert_eq!(
        parse(&envelope(&failed)).unwrap().verdicts.virus,
        Verdict::Fail
    );
}

#[test]
fn a_verdict_ses_did_not_send_is_gray() {
    let mut m = ses_notification();
    m["receipt"].as_object_mut().unwrap().remove("spamVerdict");
    m["receipt"]["dkimVerdict"] = json!({});
    let verdicts = parse(&envelope(&m)).unwrap().verdicts;
    // Only a staff test delivery is `not_checked`, which passes the DMARC step.
    assert_eq!(verdicts.spam, Verdict::Gray);
    assert_eq!(verdicts.dkim, Verdict::Gray);
    assert_eq!(verdicts.spf, Verdict::Pass);
}

#[test]
fn a_body_that_is_not_a_usable_notice_says_why() {
    let setup = json!({ "Type": "SubscriptionConfirmation", "Message": "x" }).to_string();
    let mut other = ses_notification();
    other["notificationType"] = json!("Bounce");
    let not_json_inside = json!({ "Type": "Notification", "Message": "hello" }).to_string();
    let no_message = json!({ "Type": "Notification" }).to_string();
    let no_type = json!({ "mail": {}, "receipt": {} });
    let cases: [(String, NoticeError); 7] = [
        ("not json".into(), NoticeError::NotAnEnvelope),
        (setup, NoticeError::NotANotification),
        (envelope(&other), NoticeError::OtherNotification),
        (not_json_inside, NoticeError::Missing("Message")),
        (envelope(&no_type), NoticeError::Missing("notificationType")),
        (no_message, NoticeError::Missing("Message")),
        (
            envelope(&json!({ "notificationType": "Received" })),
            NoticeError::Missing("mail"),
        ),
    ];
    for (body, why) in cases {
        assert_eq!(parse(&body), Err(why), "{body}");
    }
}

#[test]
fn each_field_the_reader_needs_is_required() {
    let cases: [(&[&str], &str); 5] = [
        (&["mail", "messageId"], "mail.messageId"),
        (&["mail", "timestamp"], "mail.timestamp"),
        (&["receipt", "recipients"], "receipt.recipients"),
        (
            &["receipt", "action", "bucketName"],
            "receipt.action.bucketName",
        ),
        (
            &["receipt", "action", "objectKey"],
            "receipt.action.objectKey",
        ),
    ];
    for (path, field) in cases {
        let mut m = ses_notification();
        let mut at = &mut m;
        for step in &path[..path.len() - 1] {
            at = &mut at[*step];
        }
        at.as_object_mut().unwrap().remove(path[path.len() - 1]);
        assert_eq!(parse(&envelope(&m)), Err(NoticeError::Missing(field)));
    }
    let mut m = ses_notification();
    m["mail"]["timestamp"] = json!("yesterday");
    assert_eq!(
        parse(&envelope(&m)),
        Err(NoticeError::Missing("mail.timestamp"))
    );
}

#[test]
fn only_the_configured_bucket_and_a_raw_key_are_readable() {
    let mut notice = parse(&envelope(&ses_notification())).unwrap();
    assert!(is_readable(&notice, "oxy-dev-mail-in"));
    assert!(!is_readable(&notice, "another-bucket"));
    for key in ["held/x", "raw", "raw/", "other/raw/x", "/raw/x", "../raw/x"] {
        notice.key = key.to_string();
        assert!(!is_readable(&notice, "oxy-dev-mail-in"), "{key}");
    }
    notice.key = "raw/abc".into();
    assert!(is_readable(&notice, "oxy-dev-mail-in"));
}

#[test]
fn a_recipient_is_on_the_domain_whatever_its_case() {
    assert!(is_on_domain(
        "acme--receipts@in.example.com",
        "in.example.com"
    ));
    assert!(is_on_domain(
        " Acme--Receipts@IN.Example.COM ",
        "in.example.com"
    ));
    assert!(!is_on_domain("a@elsewhere.example", "in.example.com"));
    assert!(!is_on_domain("a@sub.in.example.com", "in.example.com"));
    assert!(!is_on_domain("no-at-sign", "in.example.com"));
}

#[test]
fn only_what_is_certainly_not_mail_may_be_deleted_unread() {
    for gone in [
        NoticeError::NotAnEnvelope,
        NoticeError::NotANotification,
        NoticeError::OtherNotification,
    ] {
        assert!(gone.is_certainly_not_mail(), "{gone:?}");
    }
    for kept in [NoticeError::Missing("receipt.recipients")] {
        assert!(!kept.is_certainly_not_mail(), "{kept:?}");
    }
}
