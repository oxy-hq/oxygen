//! The reader over a fake queue and a fake intake: no AWS, no database.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use oxy_custom_apps_runtime::mail_intake::{
    MailError, MailIntake, MailOutcome, MailRequest, MailTarget, Verdict,
};
use sea_orm::DatabaseConnection;
use serde_json::json;
use uuid::Uuid;

use super::fake::FakeSource;
use super::notice::tests::{envelope, ses_notification};
use super::*;

const BUCKET: &str = "oxy-dev-mail-in";
const DOMAIN: &str = "in.example.com";
const KEY: &str = "raw/d6iitobk75ur44p8kdnnp7g2n800";

/// What the fake intake was asked, and what it answers: by recipient, else
/// `delivered`.
#[derive(Default)]
struct FakeIntake {
    calls: Mutex<Vec<Call>>,
    answers: Mutex<Vec<(String, Result<MailOutcome, String>)>>,
    panics_on: Mutex<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Call {
    to: String,
    source_id: Option<String>,
    received_at: DateTime<Utc>,
    test: bool,
    hold_when_paused: bool,
    verdicts_spam: Verdict,
    verdicts_dmarc: Verdict,
    raw: Vec<u8>,
}

impl FakeIntake {
    fn answer(&self, recipient: &str, answer: Result<MailOutcome, &str>) {
        self.answers
            .lock()
            .unwrap()
            .push((recipient.to_string(), answer.map_err(str::to_string)));
    }

    fn panic_on(&self, recipient: String) {
        *self.panics_on.lock().unwrap() = Some(recipient);
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl MailIntake for FakeIntake {
    async fn receive(
        &self,
        _db: &DatabaseConnection,
        request: MailRequest<'_>,
    ) -> Result<MailOutcome, MailError> {
        let MailTarget::Address(to) = request.target else {
            panic!("the reader addresses by recipient");
        };
        self.calls.lock().unwrap().push(Call {
            to: to.clone(),
            source_id: request.source_id.map(str::to_string),
            received_at: request.received_at,
            test: request.test,
            hold_when_paused: request.hold_when_paused,
            verdicts_spam: request.verdicts.spam,
            verdicts_dmarc: request.verdicts.dmarc,
            raw: request.raw.to_vec(),
        });
        let panics = self.panics_on.lock().unwrap().as_deref() == Some(to.as_str());
        assert!(!panics, "a message the parser cannot survive");
        let answers = self.answers.lock().unwrap();
        match answers.iter().find(|(r, _)| *r == to) {
            Some((_, Err(why))) => Err(MailError::Failed(why.clone())),
            Some((_, Ok(outcome))) => Ok(outcome.clone()),
            None => Ok(MailOutcome::Delivered {
                id: "m_1".into(),
                run_id: "r_1".into(),
            }),
        }
    }

    async fn release(
        &self,
        _db: &DatabaseConnection,
        _target: (Uuid, &oxy_shared::custom_app_environment::AppEnvironment),
        _id: &str,
        _released_by: Uuid,
    ) -> Result<MailOutcome, MailError> {
        unreachable!("the reader never releases")
    }

    async fn open(
        &self,
        _target: (Uuid, &oxy_shared::custom_app_environment::AppEnvironment),
        _id: &str,
    ) -> Result<Option<oxy_custom_apps_runtime::mail_record::OpenedMail>, MailError> {
        unreachable!("the reader never opens")
    }

    async fn attachment(
        &self,
        _target: (Uuid, &oxy_shared::custom_app_environment::AppEnvironment),
        _id: &str,
        _n: usize,
    ) -> Result<oxy_custom_apps_runtime::mail_record::MailFile, MailError> {
        unreachable!("the reader never opens")
    }

    async fn run_again(
        &self,
        _db: &DatabaseConnection,
        _target: (Uuid, &oxy_shared::custom_app_environment::AppEnvironment),
        _id: &str,
    ) -> Result<MailOutcome, MailError> {
        unreachable!("the reader never runs again")
    }
}

struct Rig {
    source: Arc<FakeSource>,
    intake: Arc<FakeIntake>,
    reader: MailReader,
}

fn rig() -> Rig {
    let source = Arc::new(FakeSource::default());
    let intake = Arc::new(FakeIntake::default());
    let reader = MailReader::new(
        source.clone(),
        intake.clone(),
        ReaderConfig {
            bucket: BUCKET.into(),
            domain: DOMAIN.into(),
        },
    );
    Rig {
        source,
        intake,
        reader,
    }
}

impl Rig {
    async fn run_pass(&self) -> BatchReport {
        let batch = self.reader.receive().await.unwrap();
        self.reader
            .handle_batch(&DatabaseConnection::default(), &batch)
            .await
    }
}

fn two_recipients() -> serde_json::Value {
    let mut m = ses_notification();
    m["receipt"]["recipients"] = json!([
        "acme--receipts@in.example.com",
        "Acme--Orders@IN.example.com"
    ]);
    m
}

#[tokio::test]
async fn one_message_to_two_apps_is_two_deliveries_and_one_object_delete() {
    let rig = rig();
    rig.source.push("rcpt-1", envelope(&two_recipients()));
    rig.source.put_object(KEY, b"raw message");
    let report = rig.run_pass().await;
    assert_eq!(
        report,
        BatchReport {
            deleted: 1,
            kept: 0
        }
    );
    let calls = rig.intake.calls();
    let sources: Vec<_> = calls.iter().map(|c| c.source_id.clone().unwrap()).collect();
    assert_eq!(
        sources,
        [
            "d6iitobk75ur44p8kdnnp7g2n800:acme--orders@in.example.com",
            "d6iitobk75ur44p8kdnnp7g2n800:acme--receipts@in.example.com",
        ]
    );
    assert_eq!(calls[0].to, "acme--orders@in.example.com");
    assert!(calls.iter().all(|c| !c.test && c.hold_when_paused));
    assert!(calls.iter().all(|c| c.raw == b"raw message"));
    assert_eq!(rig.source.deleted_objects(), [KEY]);
    assert_eq!(rig.source.deleted_messages(), ["rcpt-1"]);
}

#[tokio::test]
async fn a_recipient_outside_the_domain_is_not_delivered() {
    let rig = rig();
    rig.source.push("rcpt-1", envelope(&ses_notification()));
    rig.source.put_object(KEY, b"raw");
    rig.run_pass().await;
    let to: Vec<_> = rig.intake.calls().into_iter().map(|c| c.to).collect();
    assert_eq!(to, ["acme--receipts@in.example.com"]);
}

#[tokio::test]
async fn the_ses_verdicts_and_timestamp_reach_the_intake() {
    let rig = rig();
    rig.source.push("rcpt-1", envelope(&ses_notification()));
    rig.source.put_object(KEY, b"raw");
    rig.run_pass().await;
    let call = rig.intake.calls().remove(0);
    assert_eq!(call.verdicts_spam, Verdict::Pass);
    assert_eq!(
        call.received_at,
        "2026-12-22T10:00:01.936Z".parse::<DateTime<Utc>>().unwrap()
    );
}

#[tokio::test]
async fn a_redelivered_notice_asks_the_intake_the_same_thing() {
    let rig = rig();
    rig.source.put_object(KEY, b"raw");
    // The first try fails after the intake was asked, so the queue shows the
    // notice again, as SQS does after its visibility timeout.
    rig.intake
        .answer("acme--receipts@in.example.com", Err("the database is down"));
    rig.source.push("first", envelope(&ses_notification()));
    assert_eq!(rig.run_pass().await.kept, 1);
    rig.intake.answers.lock().unwrap().clear();
    rig.source.push("second", envelope(&ses_notification()));
    assert_eq!(rig.run_pass().await.deleted, 1);
    let calls = rig.intake.calls();
    assert_eq!(calls.len(), 2);
    // The same source id and time make the same mail id (`input::mail_id`).
    assert_eq!(calls[0], calls[1]);
    assert_eq!(rig.source.deleted_messages(), ["second"]);
}

#[tokio::test]
async fn a_notice_naming_another_bucket_or_key_is_deleted_and_nothing_is_read() {
    for (bucket, key) in [
        ("someone-elses-bucket", KEY),
        (BUCKET, "other/secret"),
        (BUCKET, "raw/"),
    ] {
        let rig = rig();
        let mut m = ses_notification();
        m["receipt"]["action"]["bucketName"] = json!(bucket);
        m["receipt"]["action"]["objectKey"] = json!(key);
        rig.source.push("rcpt-1", envelope(&m));
        rig.source.put_object(key, b"not for us");
        let report = rig.run_pass().await;
        assert_eq!(
            report,
            BatchReport {
                deleted: 1,
                kept: 0
            },
            "{bucket} {key}"
        );
        assert_eq!(rig.source.reads(), Vec::<String>::new(), "{bucket} {key}");
        assert!(rig.source.deleted_objects().is_empty(), "{bucket} {key}");
        assert_eq!(rig.source.deleted_messages(), ["rcpt-1"]);
        assert!(rig.intake.calls().is_empty());
    }
}

#[tokio::test]
async fn a_body_that_is_certainly_not_mail_is_deleted_unread() {
    let mut bounce = ses_notification();
    bounce["notificationType"] = json!("Bounce");
    let bodies = [
        "not json".to_string(),
        json!({ "Type": "SubscriptionConfirmation" }).to_string(),
        envelope(&bounce),
    ];
    let rig = rig();
    for (n, body) in bodies.into_iter().enumerate() {
        rig.source.push(&format!("rcpt-{n}"), body);
    }
    let report = rig.run_pass().await;
    assert_eq!(
        report,
        BatchReport {
            deleted: 3,
            kept: 0
        }
    );
    assert_eq!(
        rig.source.deleted_messages(),
        ["rcpt-0", "rcpt-1", "rcpt-2"]
    );
    assert!(rig.intake.calls().is_empty());
}

/// A notification that may be a real message but cannot be read is kept, so a
/// bug or a field AWS changed does not delete mail: the queue shows it again,
/// and after five receives it is in the dead-letter queue with its object.
#[tokio::test]
async fn a_notice_that_may_be_mail_but_cannot_be_read_is_kept() {
    let mut no_recipients = ses_notification();
    no_recipients["receipt"]
        .as_object_mut()
        .unwrap()
        .remove("recipients");
    let mut bad_time = ses_notification();
    bad_time["mail"]["timestamp"] = json!("yesterday");
    let mut no_type = ses_notification();
    no_type.as_object_mut().unwrap().remove("notificationType");
    let inner_not_json = json!({ "Type": "Notification", "Message": "hello" }).to_string();
    for body in [
        envelope(&no_recipients),
        envelope(&bad_time),
        envelope(&no_type),
        inner_not_json,
    ] {
        let rig = rig();
        rig.source.push("rcpt-1", body.clone());
        rig.source.put_object(KEY, b"raw");
        assert_eq!(
            rig.run_pass().await,
            BatchReport {
                deleted: 0,
                kept: 1
            },
            "{body}"
        );
        assert!(rig.source.deleted_messages().is_empty(), "{body}");
        assert!(rig.source.deleted_objects().is_empty(), "{body}");
        assert!(rig.intake.calls().is_empty(), "{body}");
    }
}

#[tokio::test]
async fn a_missing_object_deletes_the_queue_message_only() {
    let rig = rig();
    rig.source.push("rcpt-1", envelope(&ses_notification()));
    let report = rig.run_pass().await;
    assert_eq!(
        report,
        BatchReport {
            deleted: 1,
            kept: 0
        }
    );
    assert_eq!(rig.source.deleted_messages(), ["rcpt-1"]);
    assert!(rig.source.deleted_objects().is_empty());
    assert!(rig.intake.calls().is_empty());
}

#[tokio::test]
async fn one_address_written_two_ways_is_one_delivery() {
    let rig = rig();
    let mut m = ses_notification();
    m["receipt"]["recipients"] = json!([
        "acme--receipts@in.example.com",
        "ACME--Receipts@in.example.com"
    ]);
    rig.source.push("rcpt-1", envelope(&m));
    rig.source.put_object(KEY, b"raw");
    rig.run_pass().await;
    assert_eq!(rig.intake.calls().len(), 1);
}

#[tokio::test]
async fn a_message_that_panics_is_kept_and_the_next_one_is_still_read() {
    let rig = rig();
    rig.intake
        .panic_on("acme--orders@in.example.com".to_string());
    rig.source.push("bad", envelope(&two_recipients()));
    rig.source.push("good", envelope(&ses_notification()));
    rig.source.put_object(KEY, b"raw");
    let report = rig.run_pass().await;
    assert_eq!(
        report,
        BatchReport {
            deleted: 1,
            kept: 1
        }
    );
    assert_eq!(rig.source.deleted_messages(), ["good"]);
}

#[tokio::test]
async fn an_intake_error_deletes_nothing() {
    let rig = rig();
    rig.intake
        .answer("acme--orders@in.example.com", Err("the database is down"));
    rig.source.push("rcpt-1", envelope(&two_recipients()));
    rig.source.put_object(KEY, b"raw");
    let report = rig.run_pass().await;
    assert_eq!(
        report,
        BatchReport {
            deleted: 0,
            kept: 1
        }
    );
    assert!(rig.source.deleted_objects().is_empty());
    assert!(rig.source.deleted_messages().is_empty());
}

#[tokio::test]
async fn a_failed_read_deletes_nothing_and_the_next_message_is_still_handled() {
    let rig = rig();
    rig.source.push("rcpt-1", envelope(&ses_notification()));
    rig.source.put_object(KEY, b"raw");
    rig.source.fail_reads();
    rig.source.push("rcpt-2", "not json".into());
    let report = rig.run_pass().await;
    assert_eq!(
        report,
        BatchReport {
            deleted: 1,
            kept: 1
        }
    );
    assert_eq!(rig.source.deleted_messages(), ["rcpt-2"]);
    assert!(rig.source.deleted_objects().is_empty());
}

#[tokio::test]
async fn every_final_outcome_deletes_the_object_then_the_message() {
    use oxy_custom_apps_runtime::mail_intake::{DropReason, HoldReason};
    let finals = [
        MailOutcome::Delivered {
            id: "m_1".into(),
            run_id: "r".into(),
        },
        MailOutcome::Held {
            id: "m_1".into(),
            reason: HoldReason::Paused,
        },
        MailOutcome::Dropped {
            id: "m_1".into(),
            reason: DropReason::HeldFull,
        },
        MailOutcome::NoSuchAddress,
        MailOutcome::Unreadable,
    ];
    for outcome in finals {
        let rig = rig();
        rig.intake
            .answer("acme--receipts@in.example.com", Ok(outcome.clone()));
        rig.source.push("rcpt-1", envelope(&ses_notification()));
        rig.source.put_object(KEY, b"raw");
        assert_eq!(rig.run_pass().await.deleted, 1, "{outcome:?}");
        assert_eq!(rig.source.deleted_objects(), [KEY], "{outcome:?}");
    }
}

#[tokio::test]
async fn a_paused_answer_is_not_final() {
    let rig = rig();
    rig.intake
        .answer("acme--receipts@in.example.com", Ok(MailOutcome::Paused));
    rig.source.push("rcpt-1", envelope(&ses_notification()));
    rig.source.put_object(KEY, b"raw");
    assert_eq!(
        rig.run_pass().await,
        BatchReport {
            deleted: 0,
            kept: 1
        }
    );
    assert!(rig.source.deleted_objects().is_empty());
}

#[tokio::test]
async fn an_object_over_the_limit_is_unreadable_and_deleted() {
    let rig = rig();
    rig.source.push("rcpt-1", envelope(&ses_notification()));
    let too_big = vec![0u8; oxy_custom_apps::storage::held_mail::MAX_HELD_BYTES + 1];
    rig.source.put_object(KEY, &too_big);
    assert_eq!(rig.run_pass().await.deleted, 1);
    assert!(rig.intake.calls().is_empty());
    assert_eq!(rig.source.deleted_objects(), [KEY]);
}

#[tokio::test]
async fn a_notice_with_no_dmarc_verdict_reaches_the_intake_as_gray() {
    let rig = rig();
    let mut m = ses_notification();
    m["receipt"].as_object_mut().unwrap().remove("dmarcVerdict");
    rig.source.push("rcpt-1", envelope(&m));
    rig.source.put_object(KEY, b"raw");
    rig.run_pass().await;
    // `not_checked` would pass the sender policy's DMARC step; gray is held.
    assert_eq!(rig.intake.calls()[0].verdicts_dmarc, Verdict::Gray);
}
