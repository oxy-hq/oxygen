//! The inbox's window (`oxy_api_notifications::inbox_retention`) against a
//! real Oxy database and a real org OLTP store.
//!
//! What only live tables show: an old app send's text leaves the org's store
//! before its inbox rows, delivery rows and send leave Oxy's; a young one
//! stays; the idempotency key goes with the send, so the same key sends again;
//! a platform notice whose row went is still never sent twice; a store that
//! cannot be reached keeps its org's rows; rows no send leads to go too; and a
//! second pass does nothing.
//!
//! Each test has a database of its own (`fresh_db`), so a pass sees only what
//! the test seeded.
//!
//! Run with:
//! `cargo nextest run -p oxy-api-notifications --test integration -E 'test(inbox_retention)'`

use chrono::Utc;
use entity::workspaces::WorkspaceStatus;
use entity::{notification_sends, notifications};
use oxy_api_notifications::inbox_retention::{Limits, SweepStats, sweep_once, sweep_with};
use oxy_notifications::platform::kinds::WORKSPACE_READY;
use oxy_notifications::platform::workspace_ready::notify_workspace_ready;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, DatabaseBackend, DatabaseConnection,
    EntityTrait, Statement,
};
use uuid::Uuid;

use crate::common::{Schema, fresh_db};
use crate::notifications_send::{outgoing, seed_world, signals};
use crate::oltp_fx::with_fx_on;
use crate::platform_notices::fixture::{seed_org, seed_user, seed_workspace, told};
use crate::with_live::send::send;

const WINDOW: u32 = 30;

/// Move a send and its inbox rows `days` into the past.
async fn age_send(db: &DatabaseConnection, send_id: Uuid, days: i32) {
    for sql in [
        "UPDATE notification_sends SET created_at = now() - make_interval(days => $2) \
         WHERE id = $1",
        "UPDATE notifications SET created_at = now() - make_interval(days => $2) \
         WHERE message_id = $1",
    ] {
        db.execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            sql,
            [send_id.into(), days.into()],
        ))
        .await
        .expect("age the send");
    }
}

async fn delivery_rows(db: &DatabaseConnection, signal: Uuid) -> i64 {
    db.query_one_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT count(*) AS n FROM notification_deliveries WHERE notification_id = $1",
        [signal.into()],
    ))
    .await
    .expect("count deliveries")
    .expect("a count")
    .try_get::<i64>("", "n")
    .unwrap()
}

/// An app's send past the window: its text leaves the org's store and its
/// rows leave Oxy's, delivery rows included; a young send is untouched. Its
/// idempotency key went with it, so the same key sends again. A second pass
/// finds nothing.
#[tokio::test]
async fn inbox_retention_takes_an_old_app_send_with_its_content() {
    with_fx_on(Schema::All, |fx| async move {
        fx.provisioner
            .provision(fx.org_id)
            .await
            .expect("provision");
        let w = seed_world(&fx.db, fx.org_id).await;
        let queue = &*crate::durable_run_queue::RUN_QUEUE;
        let mut keyed = outgoing(fx.org_id, &w, vec![w.member, w.teammate]);
        keyed.idempotency_key = Some("overdue:42".into());
        let old = send(&fx.db, queue, &crate::NoSlack, keyed.clone())
            .await
            .expect("old send");
        let young = send(
            &fx.db,
            queue,
            &crate::NoSlack,
            outgoing(fx.org_id, &w, vec![w.member]),
        )
        .await
        .expect("young send");
        let old_signal = signals(&fx.db, old.id).await[0].id;
        fx.db
            .execute_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "INSERT INTO notification_deliveries (notification_id, channel, status) \
                 VALUES ($1, 'push', 'sent')",
                [old_signal.into()],
            ))
            .await
            .expect("seed a delivery");
        age_send(&fx.db, old.id, WINDOW as i32 + 1).await;

        let stats = sweep_once(&fx.db, Utc::now(), WINDOW).await.expect("sweep");
        assert_eq!(
            stats,
            SweepStats {
                sends: 1,
                notifications: 2,
                stragglers: 0,
                contents: 1,
                held: 0,
            }
        );
        assert!(signals(&fx.db, old.id).await.is_empty());
        assert_eq!(delivery_rows(&fx.db, old_signal).await, 0);
        assert!(
            notification_sends::Entity::find_by_id(old.id)
                .one(&fx.db)
                .await
                .unwrap()
                .is_none()
        );
        let left = oxy_oltp::inbox::read(&fx.db, fx.org_id, &[old.id, young.id])
            .await
            .expect("read the store");
        assert_eq!(
            left.iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![young.id],
            "the old text left the org's store; the young one stayed"
        );
        assert_eq!(signals(&fx.db, young.id).await.len(), 1);

        let nothing = sweep_once(&fx.db, Utc::now(), WINDOW).await.expect("again");
        assert_eq!(
            nothing,
            SweepStats::default(),
            "a second pass has nothing to do"
        );

        let again = send(&fx.db, queue, &crate::NoSlack, keyed)
            .await
            .expect("resend");
        assert!(
            !again.deduplicated,
            "the key went with the send, so the same key sends again"
        );
    })
    .await;
}

/// A platform notice whose row the window took is still never sent twice:
/// its key stays behind.
#[tokio::test]
async fn inbox_retention_never_lets_a_platform_notice_be_sent_twice() {
    let (db, _url) = fresh_db(Schema::All).await;
    let org = seed_org(&db).await;
    let workspace = seed_workspace(
        &db,
        org.id,
        "Sales",
        WorkspaceStatus::Ready,
        Some(org.admin),
    )
    .await;
    let queue = &*crate::durable_run_queue::RUN_QUEUE;
    let first = notify_workspace_ready(&db, queue, workspace)
        .await
        .unwrap()
        .expect("sent");
    assert!(first.recipients > 0);
    age_send(&db, first.id.expect("a send"), WINDOW as i32 + 5).await;

    let stats = sweep_once(&db, Utc::now(), WINDOW).await.expect("sweep");
    assert_eq!(stats.sends, 1);
    assert_eq!(stats.notifications, first.recipients as u64);
    assert_eq!(
        stats.contents, 0,
        "a platform notice keeps no text in a store"
    );
    assert!(
        told(&db, WORKSPACE_READY, &workspace.to_string())
            .await
            .is_empty()
    );

    let second = notify_workspace_ready(&db, queue, workspace)
        .await
        .unwrap()
        .expect("asked");
    assert_eq!(
        (second.recipients, second.already_told),
        (0, first.recipients),
        "everyone told before is still told"
    );
    assert!(
        told(&db, WORKSPACE_READY, &workspace.to_string())
            .await
            .is_empty()
    );
}

/// A store that cannot be reached keeps its org's rows, text and all, for the
/// next pass, which takes them once it is back.
#[tokio::test]
async fn inbox_retention_keeps_an_orgs_rows_while_its_store_is_down() {
    with_fx_on(Schema::All, |fx| async move {
        fx.provisioner
            .provision(fx.org_id)
            .await
            .expect("provision");
        let w = seed_world(&fx.db, fx.org_id).await;
        let queue = &*crate::durable_run_queue::RUN_QUEUE;
        let old = send(
            &fx.db,
            queue,
            &crate::NoSlack,
            outgoing(fx.org_id, &w, vec![w.member]),
        )
        .await
        .expect("send");
        age_send(&fx.db, old.id, WINDOW as i32 + 1).await;
        let set_status = |status: &'static str| {
            let db = fx.db.clone();
            let org = fx.org_id;
            async move {
                db.execute_raw(Statement::from_sql_and_values(
                    DatabaseBackend::Postgres,
                    "UPDATE oltp_tenants SET status = $2 WHERE org_id = $1",
                    [org.into(), status.into()],
                ))
                .await
                .expect("set the tenant's status");
            }
        };

        set_status("failed").await;
        let held = sweep_once(&fx.db, Utc::now(), WINDOW).await.expect("sweep");
        assert_eq!((held.sends, held.held), (0, 1));
        assert_eq!(
            signals(&fx.db, old.id).await.len(),
            1,
            "kept for the next pass"
        );

        set_status("active").await;
        let swept = sweep_once(&fx.db, Utc::now(), WINDOW).await.expect("sweep");
        assert_eq!((swept.sends, swept.contents, swept.held), (1, 1, 0));
        assert!(signals(&fx.db, old.id).await.is_empty());
    })
    .await;
}

async fn seed_signal(
    db: &DatabaseConnection,
    (org, user): (Uuid, Uuid),
    message_id: Option<Uuid>,
    app_id: Option<Uuid>,
    days_ago: i64,
) -> Uuid {
    let id = Uuid::new_v4();
    notifications::ActiveModel {
        id: Set(id),
        org_id: Set(org),
        user_id: Set(user),
        kind: Set("announcement".into()),
        title: Set("legacy text on the row".into()),
        body: Set(None),
        link: Set(None),
        subject_kind: Set(None),
        subject_id: Set(None),
        created_at: Set((Utc::now() - chrono::Duration::days(days_ago)).fixed_offset()),
        read_at: Set(None),
        message_id: Set(message_id),
        app_id: Set(app_id),
        thread_key: Set(None),
    }
    .insert(db)
    .await
    .expect("seed a notification");
    id
}

/// Rows no send leads to go by age too: a legacy row with its text on it, and
/// an app's row whose send went with the app, in an org with no store (no
/// text to wait for). Young ones stay. Small batches walk the cursor.
#[tokio::test]
async fn inbox_retention_takes_rows_no_send_leads_to() {
    let (db, _url) = fresh_db(Schema::All).await;
    let org = seed_org(&db).await;
    let user = seed_user(&db).await;
    let mut old = Vec::new();
    for i in 0..5 {
        // Even: an app's row whose send is gone; odd: a legacy row.
        let app = (i % 2 == 0).then(Uuid::new_v4);
        old.push(seed_signal(&db, (org.id, user), app.map(|_| Uuid::new_v4()), app, 40).await);
    }
    let young = seed_signal(&db, (org.id, user), None, None, 2).await;

    let limits = Limits {
        straggler_batch: 2,
        ..Limits::PRODUCTION
    };
    let stats = sweep_with(&db, Utc::now(), WINDOW, limits)
        .await
        .expect("sweep");
    assert_eq!(stats.stragglers, old.len() as u64);
    assert_eq!(stats.held, 0, "an org with no store holds nothing back");
    for id in old {
        assert!(
            notifications::Entity::find_by_id(id)
                .one(&db)
                .await
                .unwrap()
                .is_none()
        );
    }
    assert!(
        notifications::Entity::find_by_id(young)
            .one(&db)
            .await
            .unwrap()
            .is_some()
    );
}
