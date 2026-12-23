//! What keeps inbound mail safe to leave on: a repeat never runs twice, a
//! forged or doubled sender is held, a flood is held and then dropped, a mail
//! run is retried, and a deleted app's mail goes with it.
//!
//! Through the same intake and database as [`crate::mail_in`]; the pure rules
//! have their own tables of cases beside them.

use entity::apps;
use oxy_custom_apps::storage::{held_mail, mail_deletions, mail_receipts, mail_senders};
use oxy_custom_apps_runtime::mail_intake::{
    DropReason, HoldReason, MailOutcome, Verdict, Verdicts,
};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{ConnectionTrait, DatabaseConnection};
use uuid::Uuid;

use crate::custom_app_functions_fixture::seeded_tenant;
use crate::mail_in::{
    deliver, deliver_as, mailed_app, message, passing, queued_mail, set_paused,
    use_a_scratch_object_store,
};

const STAGING: AppEnvironment = AppEnvironment::Staging;

async fn execute(db: &DatabaseConnection, sql: &str) -> u64 {
    db.execute_unprepared(sql)
        .await
        .expect("execute")
        .rows_affected()
}

/// The tasks `app`'s mail has started, whatever became of them.
async fn mail_tasks(db: &DatabaseConnection, app: Uuid) -> Vec<serde_json::Value> {
    let sql = format!(
        "SELECT to_jsonb(q) AS task FROM agentic_task_queue q \
          WHERE spec->'payload'->>'app_id' = '{app}' AND spec->'payload'->>'trigger' = 'mail'"
    );
    db.query_all_raw(sea_orm::Statement::from_string(
        sea_orm::DatabaseBackend::Postgres,
        sql,
    ))
    .await
    .expect("read the queue")
    .into_iter()
    .map(|row| row.try_get("", "task").expect("task"))
    .collect()
}

fn reason(outcome: &MailOutcome) -> Option<&'static str> {
    outcome.reason()
}

#[tokio::test]
async fn a_repeat_after_the_run_has_finished_starts_nothing() {
    use_a_scratch_object_store();
    let t = seeded_tenant().await;
    let app = mailed_app(&t, "mail-repeat").await;
    let raw = message("pat@costco.com", "Invoice");
    let first = deliver(&t.db, &app, &raw, (passing(), Some("ses-r"))).await;
    // The queue dedupes live tasks only: this one is over.
    let done = "UPDATE agentic_task_queue SET queue_status = 'completed' \
                 WHERE spec->'payload'->>'trigger' = 'mail'";
    assert_eq!(execute(&t.db, done).await, 1);

    let again = deliver(&t.db, &app, &raw, (passing(), Some("ses-r"))).await;
    assert!(matches!(again, MailOutcome::Duplicate { .. }), "{again:?}");
    assert_eq!(again.run_id(), first.run_id());
    assert_eq!(mail_tasks(&t.db, app.id).await.len(), 1);

    // Another message is another run.
    let other = deliver(&t.db, &app, &raw, (passing(), Some("ses-other"))).await;
    assert!(matches!(other, MailOutcome::Delivered { .. }), "{other:?}");
    assert_eq!(mail_tasks(&t.db, app.id).await.len(), 2);
}

#[tokio::test]
async fn a_mail_run_is_queued_with_retries() {
    use_a_scratch_object_store();
    let t = seeded_tenant().await;
    let app = mailed_app(&t, "mail-retries").await;
    let raw = message("pat@costco.com", "Invoice");
    deliver(&t.db, &app, &raw, (passing(), Some("ses-1"))).await;
    let tasks = mail_tasks(&t.db, app.id).await;
    assert_eq!(tasks[0]["policy"]["retry"]["max_retries"], 2, "{tasks:?}");
}

#[tokio::test]
async fn a_message_nobody_vouched_for_is_held_with_its_reason() {
    use_a_scratch_object_store();
    let t = seeded_tenant().await;
    let app = mailed_app(&t, "mail-forged").await;
    let forged = Verdicts {
        dmarc: Verdict::Fail,
        ..passing()
    };
    let unscanned = Verdicts {
        virus: Verdict::Gray,
        ..passing()
    };
    let doubled = String::from_utf8(message("pat@costco.com", "Two"))
        .unwrap()
        .replacen("From: ", "From: eve@evil.test\r\nFrom: ", 1)
        .into_bytes();
    let plain = message("pat@costco.com", "One");
    for (raw, verdicts, source, expected) in [
        (&plain, forged, "ses-1", "dmarc"),
        (&plain, unscanned, "ses-2", "not_scanned"),
        (&doubled, passing(), "ses-3", "ambiguous_sender"),
    ] {
        let outcome = deliver(&t.db, &app, raw, (verdicts, Some(source))).await;
        assert_eq!(outcome.label(), "held", "{outcome:?}");
        assert_eq!(reason(&outcome), Some(expected));
    }
    assert!(queued_mail(&t.db, app.id).await.is_empty());
}

/// Move the one hourly count of `kind` on to `count`, in this hour and the next:
/// a test that runs across the hour finds the same.
async fn spend(db: &DatabaseConnection, kind: &str, count: u64) {
    let this_hour =
        format!("UPDATE rate_limit_windows SET count = {count} WHERE key LIKE 'mail_in:{kind}:%'");
    assert_eq!(execute(db, &this_hour).await, 1, "one {kind} count");
    let next_hour = format!(
        "INSERT INTO rate_limit_windows (key, window_start, expires_at, count) \
         SELECT key, window_start + interval '1 hour', expires_at + interval '1 hour', count \
           FROM rate_limit_windows WHERE key LIKE 'mail_in:{kind}:%'"
    );
    assert_eq!(execute(db, &next_hour).await, 1);
}

async fn count(db: &DatabaseConnection, sql: &str) -> i64 {
    let statement =
        sea_orm::Statement::from_string(sea_orm::DatabaseBackend::Postgres, sql.to_string());
    let row = db.query_one_raw(statement).await.expect("count");
    row.expect("one row").try_get("", "n").expect("n")
}

#[tokio::test]
async fn a_sender_past_the_hour_is_held_and_another_is_not() {
    use_a_scratch_object_store();
    let t = seeded_tenant().await;
    let app = mailed_app(&t, "mail-flood").await;
    let from = |who: &str| message(&format!("{who}@costco.com"), "Invoice");
    let first = deliver(&t.db, &app, &from("loop"), (passing(), Some("1"))).await;
    assert_eq!(first.label(), "delivered");
    spend(&t.db, "sender", 300).await;

    let over = deliver(&t.db, &app, &from("loop"), (passing(), Some("2"))).await;
    assert!(
        matches!(
            over,
            MailOutcome::Held {
                reason: HoldReason::RateLimited,
                ..
            }
        ),
        "{over:?}"
    );
    let other = deliver(&t.db, &app, &from("pat"), (passing(), Some("3"))).await;
    assert_eq!(other.label(), "delivered");

    // Mail nobody vouched for never spends the sender's hour.
    let forged = Verdicts {
        dmarc: Verdict::Fail,
        ..passing()
    };
    let before = held_mail::count(app.id, &STAGING).await.unwrap();
    deliver(&t.db, &app, &from("new"), (forged, Some("4"))).await;
    assert_eq!(
        held_mail::count(app.id, &STAGING).await.unwrap(),
        before + 1
    );
    let senders =
        "SELECT count(DISTINCT key) AS n FROM rate_limit_windows WHERE key LIKE 'mail_in:sender:%'";
    assert_eq!(count(&t.db, senders).await, 2, "loop and pat, not new");
}

#[tokio::test]
async fn strangers_past_the_hour_are_dropped_and_leave_no_row_each() {
    use_a_scratch_object_store();
    let t = seeded_tenant().await;
    let app = mailed_app(&t, "mail-strangers").await;
    let raw = message("stranger@evil.test", "Hi");
    let first = deliver(&t.db, &app, &raw, (passing(), Some("1"))).await;
    assert_eq!(first.label(), "held");
    spend(&t.db, "held", 200).await;
    let audited = "SELECT count(*) AS n FROM audit_events WHERE action = 'app.mail.received'";
    assert_eq!(count(&t.db, audited).await, 1);

    let over = deliver(&t.db, &app, &raw, (passing(), Some("2"))).await;
    assert!(
        matches!(
            over,
            MailOutcome::Dropped {
                reason: DropReason::RateLimited,
                ..
            }
        ),
        "{over:?}"
    );
    assert_eq!(held_mail::count(app.id, &STAGING).await.unwrap(), 1);
    assert_eq!(count(&t.db, audited).await, 1, "no row for the flood");
}

/// The held store's hour counts every hold, not only a stranger's: a member's
/// mail loop, and a paused app's mail, must not fill it either.
#[tokio::test]
async fn a_loop_and_a_paused_app_cannot_fill_the_held_store() {
    use_a_scratch_object_store();
    let t = seeded_tenant().await;
    let app = mailed_app(&t, "mail-loop").await;
    let raw = message("loop@costco.com", "Invoice");
    let first = deliver(&t.db, &app, &raw, (passing(), Some("1"))).await;
    assert_eq!(first.label(), "delivered");
    spend(&t.db, "sender", 300).await;
    let held = deliver(&t.db, &app, &raw, (passing(), Some("2"))).await;
    assert_eq!(held.label(), "held");
    spend(&t.db, "held", 200).await;

    let over = deliver(&t.db, &app, &raw, (passing(), Some("3"))).await;
    assert_eq!(
        (over.label(), over.reason()),
        ("dropped", Some("rate_limited"))
    );

    set_paused(&t.db, app.id, true).await;
    let other = message("pat@costco.com", "Invoice");
    let paused = deliver_as(&t.db, &app, &other, (passing(), Some("4")), true).await;
    assert_eq!(
        (paused.label(), paused.reason()),
        ("dropped", Some("rate_limited"))
    );
    assert_eq!(held_mail::count(app.id, &STAGING).await.unwrap(), 1);
}

/// Held mail, a receipt, an allowed sender and a delivered body.
async fn fill(db: &DatabaseConnection, app: &apps::Model) -> String {
    let delivered = message("pat@costco.com", "Invoice");
    let sent = deliver(db, app, &delivered, (passing(), Some("d"))).await;
    let stranger = message("stranger@evil.test", "Hi");
    deliver(db, app, &stranger, (passing(), Some("h"))).await;
    mail_senders::add(app.id, &STAGING, "ap@vendor.com", Uuid::new_v4())
        .await
        .unwrap();
    sent.id().expect("delivered").to_string()
}

async fn mail_left(app: Uuid, delivered: &str) -> [bool; 4] {
    let silo = oxy_shared::custom_apps_planes::storage::Silo::for_environment(app, &STAGING);
    let body = silo.key(&format!("mail/{delivered}/body.txt"));
    [
        held_mail::count(app, &STAGING).await.unwrap() > 0,
        mail_receipts::run_of(app, &STAGING, delivered)
            .await
            .unwrap()
            .is_some(),
        !mail_senders::matching(app, &STAGING, "ap@vendor.com")
            .await
            .unwrap()
            .is_empty(),
        oxy_custom_apps::storage::get(&silo, &body)
            .await
            .unwrap()
            .is_some(),
    ]
}

/// No delete path but the app's own removes anything from storage: the org and
/// the workspace cascade the row away. The trigger records those too.
#[tokio::test]
async fn an_app_that_goes_with_its_org_leaves_no_mail_behind() {
    use_a_scratch_object_store();
    let t = seeded_tenant().await;
    let app = mailed_app(&t, "mail-gone").await;
    let kept = mailed_app(&t, "mail-kept").await;
    let (mail, kept_mail) = (fill(&t.db, &app).await, fill(&t.db, &kept).await);

    let delete = format!("DELETE FROM apps WHERE id = '{}'", app.id);
    assert_eq!(execute(&t.db, &delete).await, 1);
    assert_eq!(
        mail_deletions::sweep(&t.db).await.unwrap(),
        0,
        "not yet due"
    );
    assert_eq!(mail_left(app.id, &mail).await, [true; 4]);

    let due = "UPDATE app_mail_deletions SET deleted_at = now() - interval '1 hour'";
    assert_eq!(execute(&t.db, due).await, 1, "one app was deleted");
    assert_eq!(mail_deletions::sweep(&t.db).await.unwrap(), 1);
    assert_eq!(mail_left(app.id, &mail).await, [false; 4]);
    assert_eq!(mail_left(kept.id, &kept_mail).await, [true; 4]);
    assert_eq!(mail_deletions::sweep(&t.db).await.unwrap(), 0, "done once");
}

/// A row whose app exists (a restored backup, say) never costs it its mail.
#[tokio::test]
async fn an_app_that_exists_is_never_cleared() {
    use_a_scratch_object_store();
    let t = seeded_tenant().await;
    let app = mailed_app(&t, "mail-alive").await;
    let mail = fill(&t.db, &app).await;
    let row = format!(
        "INSERT INTO app_mail_deletions (app_id, deleted_at) VALUES ('{}', now() - interval '1 day')",
        app.id
    );
    execute(&t.db, &row).await;
    assert_eq!(mail_deletions::sweep(&t.db).await.unwrap(), 0);
    assert_eq!(mail_left(app.id, &mail).await, [true; 4]);
}
