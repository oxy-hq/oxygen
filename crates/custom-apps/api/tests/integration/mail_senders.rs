//! The senders a person allows for an app's environment, through the console's
//! routes: listed beside the manifest's `allowFrom`, added and removed with an
//! audit row, and added by a release. The intake then delivers their mail, and
//! holds it again once they are removed.

use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use entity::apps;
use oxy_authn::user::LOCAL_GUEST_EMAIL;
use oxy_authz::AuthenticatedUser;
use oxy_custom_apps_runtime::mail_intake::{MailIntake, MailOutcome};
use oxy_server::custom_apps_operate_door::mail::{self, AddSender, MailQuery};
use oxy_surface_core::audit::RequestActor;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use uuid::Uuid;

use crate::custom_app_functions_fixture::{Tenant, seeded_tenant};
use crate::mail_in::{deliver, mailed_app, message, passing, use_a_scratch_object_store};

/// The guest, staff by `OXY_OWNER`, who may act in the app's staging.
pub(crate) fn person(t: &Tenant) -> RequestActor {
    RequestActor::session(AuthenticatedUser {
        id: t.guest_id,
        email: Some(LOCAL_GUEST_EMAIL.to_string()),
        name: "Developer".to_string(),
        picture: None,
        credential: None,
        status: oxy_authz::UserStatus::Active,
    })
}

pub(crate) async fn staged_app(slug: &str) -> (Tenant, apps::Model) {
    use_a_scratch_object_store();
    let t = seeded_tenant().await;
    // After the seed, which leaves `OXY_OWNER` unset.
    // SAFETY: nextest runs each test in its own process.
    unsafe { std::env::set_var("OXY_OWNER", LOCAL_GUEST_EMAIL) };
    let app = mailed_app(&t, slug).await;
    (t, app)
}

pub(crate) fn staging() -> Query<MailQuery> {
    Query(MailQuery {
        environment: Some("staging".to_string()),
    })
}

async fn info(t: &Tenant, app: Uuid) -> mail::MailInfo {
    let Json(info) = mail::get_mail((Path(app), staging()), person(t), None)
        .await
        .expect("get mail");
    info
}

async fn added(t: &Tenant, app: Uuid) -> Vec<String> {
    let senders = info(t, app).await.added_senders;
    senders.into_iter().map(|s| s.pattern).collect()
}

/// The pattern's list after adding it, or the refusal's status and code.
async fn allow(t: &Tenant, app: Uuid, pattern: &str) -> Result<usize, (StatusCode, &'static str)> {
    let body = Json(AddSender {
        pattern: pattern.to_string(),
    });
    mail::add_sender((Path(app), staging()), person(t), None, body)
        .await
        .map(|Json(senders)| senders.len())
        .map_err(|e| (e.status, e.code))
}

async fn remove(t: &Tenant, app: Uuid, id: String) -> StatusCode {
    mail::remove_sender((Path((app, id)), staging()), person(t), None)
        .await
        .unwrap_or_else(|e| e.status)
}

async fn release(
    t: &Tenant,
    app: Uuid,
    id: &str,
    body: &'static str,
) -> Result<&'static str, (StatusCode, &'static str)> {
    let intake: Arc<dyn MailIntake> = crate::operate_state().mail_intake;
    mail::release_held(
        State(intake),
        (Path((app, id.to_string())), staging()),
        person(t),
        None,
        Bytes::from_static(body.as_bytes()),
    )
    .await
    .map(|Json(answer)| answer.outcome)
    .map_err(|e| (e.status, e.code))
}

/// The id a delivery from `from` was held under.
async fn held(t: &Tenant, app: &apps::Model, from: &str, source: &str) -> String {
    let raw = message(from, "Invoice");
    match deliver(&t.db, app, &raw, (passing(), Some(source))).await {
        MailOutcome::Held { id, .. } => id,
        other => panic!("expected Held, got {other:?}"),
    }
}

async fn delivered(t: &Tenant, app: &apps::Model, from: &str, source: &str) -> bool {
    let raw = message(from, "Invoice");
    let outcome = deliver(&t.db, app, &raw, (passing(), Some(source))).await;
    matches!(outcome, MailOutcome::Delivered { .. })
}

/// The `pattern`s of the app's audit rows of `action`.
async fn audited(db: &DatabaseConnection, app: Uuid, action: &str) -> Vec<String> {
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT metadata->>'pattern' AS pattern FROM audit_events \
              WHERE target_id = $1 AND action = $2 ORDER BY pattern",
            [app.to_string().into(), action.into()],
        ))
        .await
        .expect("read the audit");
    rows.into_iter()
        .map(|row| row.try_get("", "pattern").expect("pattern"))
        .collect()
}

#[tokio::test]
async fn an_added_sender_is_delivered_until_removed_and_both_are_audited() {
    let (t, app) = staged_app("mail-senders").await;
    assert!(!delivered(&t, &app, "ap@vendor.test", "ses-a").await);
    assert!(added(&t, app.id).await.is_empty());

    assert_eq!(allow(&t, app.id, " AP@Vendor.test ").await, Ok(1));
    assert_eq!(allow(&t, app.id, "ap@vendor.test").await, Ok(1), "a no-op");
    let listed = info(&t, app.id).await;
    assert_eq!(listed.allow_from, ["*@costco.com"], "the manifest's, alone");
    assert_eq!(listed.added_senders[0].pattern, "ap@vendor.test");
    assert_eq!(listed.added_senders[0].added_by, t.guest_id);
    assert!(delivered(&t, &app, "ap@vendor.test", "ses-b").await);

    let id = listed.added_senders[0].id.to_string();
    assert_eq!(remove(&t, app.id, id.clone()).await, StatusCode::NO_CONTENT);
    assert_eq!(remove(&t, app.id, id).await, StatusCode::NOT_FOUND);
    assert_eq!(
        remove(&t, app.id, "not-an-id".into()).await,
        StatusCode::NOT_FOUND
    );
    assert!(!delivered(&t, &app, "ap@vendor.test", "ses-c").await);

    assert_eq!(
        audited(&t.db, app.id, "app.mail.sender_allowed").await,
        ["ap@vendor.test"]
    );
    assert_eq!(
        audited(&t.db, app.id, "app.mail.sender_removed").await,
        ["ap@vendor.test"]
    );
}

#[tokio::test]
async fn a_refused_pattern_adds_nothing() {
    let (t, app) = staged_app("mail-refused").await;
    let unprocessable = StatusCode::UNPROCESSABLE_ENTITY;
    assert_eq!(
        allow(&t, app.id, "*").await,
        Err((unprocessable, "invalid_sender"))
    );
    assert_eq!(
        allow(&t, app.id, "*@gmail.com").await,
        Err((unprocessable, "public_domain"))
    );
    assert!(added(&t, app.id).await.is_empty());
}

#[tokio::test]
async fn a_release_can_allow_the_sender_or_its_domain() {
    let (t, app) = staged_app("mail-release-allow").await;
    let first = held(&t, &app, "ap@vendor.test", "ses-1").await;
    assert_eq!(
        release(&t, app.id, &first, r#"{"allow":"sender"}"#).await,
        Ok("delivered")
    );
    assert_eq!(added(&t, app.id).await, ["ap@vendor.test"]);

    let second = held(&t, &app, "billing@food.test", "ses-2").await;
    assert_eq!(
        release(&t, app.id, &second, r#"{"allow":"domain"}"#).await,
        Ok("delivered")
    );
    assert!(delivered(&t, &app, "other@food.test", "ses-3").await);
    assert_eq!(
        audited(&t.db, app.id, "app.mail.sender_allowed").await,
        ["*@food.test", "ap@vendor.test"]
    );
}

#[tokio::test]
async fn a_release_whose_pattern_is_refused_releases_nothing() {
    let (t, app) = staged_app("mail-release-refused").await;
    let id = held(&t, &app, "pat@gmail.com", "ses-9").await;
    assert_eq!(
        release(&t, app.id, &id, r#"{"allow":"domain"}"#).await,
        Err((StatusCode::UNPROCESSABLE_ENTITY, "public_domain"))
    );
    assert!(added(&t, app.id).await.is_empty());
    // still held: a plain release delivers it
    assert_eq!(release(&t, app.id, &id, "").await, Ok("delivered"));
    assert!(added(&t, app.id).await.is_empty(), "no body allows nothing");
}
