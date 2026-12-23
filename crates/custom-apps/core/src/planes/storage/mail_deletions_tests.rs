//! What goes, and what stays, when an app's or a sandbox's inbound mail is
//! removed; on the filesystem backend.

use super::super::held_mail::tests::id_at;
use super::super::tests::use_temp_state_dir;
use super::super::{PutOptions, RetentionPolicy, Silo, get, put};
use super::*;

const ID: &str = "m_01HZY00000000000000000000";

fn sandbox(handle: &str) -> AppEnvironment {
    AppEnvironment::Dev {
        handle: handle.into(),
    }
}

/// Mail in every place it is kept, and one file of the app's own.
async fn fill(app: Uuid, environment: &AppEnvironment) {
    let raw = (b"raw".to_vec(), b"{}".to_vec());
    held_mail::put(app, environment, ID, raw).await.unwrap();
    mail_receipts::put(app, environment, ID, "r_1")
        .await
        .unwrap();
    mail_senders::add(app, environment, "ap@vendor.com", Uuid::new_v4())
        .await
        .unwrap();
    let silo = Silo::for_environment(app, environment);
    for path in ["mail/m_1/body.txt", "uploads/own.txt"] {
        let options = PutOptions {
            allow_overwrite: true,
            ..PutOptions::default()
        };
        let none = RetentionPolicy::default();
        put(&silo, path, b"x".to_vec(), options, &none)
            .await
            .unwrap();
    }
}

/// How many of the four kinds of mail are still there.
async fn mail_left(app: Uuid, environment: &AppEnvironment) -> usize {
    let silo = Silo::for_environment(app, environment);
    let delivered = get(&silo, &silo.key("mail/m_1/body.txt")).await.unwrap();
    let held = held_mail::count(app, environment).await.unwrap();
    let receipt = mail_receipts::run_of(app, environment, ID).await.unwrap();
    let senders = mail_senders::matching(app, environment, "ap@vendor.com")
        .await
        .unwrap();
    held + usize::from(receipt.is_some()) + senders.len() + usize::from(delivered.is_some())
}

#[tokio::test]
async fn an_apps_mail_goes_from_every_environment_and_nothing_else_does() {
    let _state = use_temp_state_dir();
    let (gone, kept) = (Uuid::new_v4(), Uuid::new_v4());
    let environments = [
        AppEnvironment::Production,
        AppEnvironment::Staging,
        sandbox("ana"),
    ];
    for environment in &environments {
        fill(gone, environment).await;
        assert_eq!(mail_left(gone, environment).await, 4);
    }
    fill(kept, &AppEnvironment::Staging).await;

    delete_app_mail(gone).await.unwrap();

    for environment in &environments {
        assert_eq!(mail_left(gone, environment).await, 0, "{environment:?}");
        let silo = Silo::for_environment(gone, environment);
        let own = get(&silo, &silo.key("uploads/own.txt")).await.unwrap();
        assert!(own.is_some(), "only mail is this sweep's: {environment:?}");
    }
    assert_eq!(mail_left(kept, &AppEnvironment::Staging).await, 4);
    delete_app_mail(gone)
        .await
        .expect("a second call is a no-op");
}

#[tokio::test]
async fn deleting_an_app_or_a_sandbox_takes_its_held_mail() {
    let _state = use_temp_state_dir();
    let app = Uuid::new_v4();
    for environment in [AppEnvironment::Staging, sandbox("ana"), sandbox("ana-two")] {
        fill(app, &environment).await;
    }

    ops::delete_environment_assets(app, &sandbox("ana"))
        .await
        .unwrap();
    assert_eq!(mail_left(app, &sandbox("ana")).await, 0);
    assert_eq!(
        mail_left(app, &sandbox("ana-two")).await,
        4,
        "a sandbox whose name starts the same is another sandbox"
    );

    ops::delete_app_assets(app).await.unwrap();
    assert_eq!(mail_left(app, &AppEnvironment::Staging).await, 0);
    assert_eq!(mail_left(app, &sandbox("ana-two")).await, 0);
}

#[tokio::test]
async fn an_old_receipt_is_swept_and_a_recent_one_is_kept() {
    let _state = use_temp_state_dir();
    let app = Uuid::new_v4();
    let now = chrono::Utc::now();
    let id = |age: chrono::Duration| id_at((now - age).timestamp_millis(), 7);
    let (old, recent) = (
        id(mail_receipts::MAX_RECEIPT_AGE + chrono::Duration::hours(1)),
        id(chrono::Duration::days(1)),
    );
    for id in [&old, &recent] {
        mail_receipts::put(app, &AppEnvironment::Staging, id, "r_1")
            .await
            .unwrap();
    }
    mail_receipts::sweep_expired(now, None).await.unwrap();
    let left = |id: String| async move {
        mail_receipts::run_of(app, &AppEnvironment::Staging, &id)
            .await
            .unwrap()
    };
    assert_eq!(left(old).await, None);
    assert_eq!(left(recent).await.as_deref(), Some("r_1"));
}
