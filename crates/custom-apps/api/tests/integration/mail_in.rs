//! Inbound mail (`internal-docs/2026-12-11-document-intake-design.md` §5.3),
//! driven through the intake the console's routes call
//! (`OperateState::mail_intake`), against a real database and the filesystem
//! object store:
//!
//! - a message from a sender the function allows is stored under the app's
//!   silo and queues the function once, however many times it is delivered;
//! - a message from a stranger is held outside the app's storage and queues
//!   nothing, until a person releases it;
//! - a virus verdict drops it, and an unknown address is no such address.

use chrono::Utc;
use entity::apps;
use oxy_custom_apps_runtime::mail_intake::{
    HoldReason, MailOutcome, MailRequest, MailTarget, Verdict, Verdicts,
};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::common::demo_workspace_id;
use crate::custom_app_functions_fixture::{
    BUILD_ID, FunctionSpec, Tenant, call_function_in, publish_build, seeded_tenant,
};
use crate::sandbox_publish::app_row;

const RECEIVER_JS: &str = "export default async (req, ctx) => Response.json({ ok: true });";

fn receiver() -> FunctionSpec {
    FunctionSpec {
        name: "receive",
        manifest: json!({ "mail": { "allowFrom": ["*@costco.com"] }, "storage": { "read": true } }),
        js: RECEIVER_JS,
    }
}

/// The object store on a scratch directory, no bucket: the filesystem backend.
fn use_a_scratch_object_store() {
    let dir = std::env::temp_dir().join(format!("oxy-mail-in-{}", Uuid::new_v4()));
    // SAFETY: nextest runs each test in its own process.
    unsafe {
        std::env::remove_var("OXY_CUSTOMER_APPS_STORAGE_S3_BUCKET");
        std::env::set_var("OXY_STATE_DIR", dir);
    }
}

async fn mailed_app(t: &Tenant, slug: &str) -> apps::Model {
    let app_id = publish_build(t, slug, demo_workspace_id(), BUILD_ID, false, &[receiver()])
        .await
        .app_id;
    app_row(&t.db, app_id).await
}

fn message(from: &str, subject: &str) -> Vec<u8> {
    format!(
        "From: Pat <{from}>\r\nTo: app@mail.test\r\nSubject: {subject}\r\n\
         Content-Type: multipart/mixed; boundary=\"XX\"\r\n\r\n\
         --XX\r\nContent-Type: text/plain\r\n\r\nPlease find the invoice.\r\n\
         --XX\r\nContent-Type: application/pdf; name=\"inv.pdf\"\r\n\
         Content-Disposition: attachment; filename=\"inv.pdf\"\r\n\
         Content-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQ=\r\n--XX--\r\n"
    )
    .into_bytes()
}

fn passing() -> Verdicts {
    Verdicts {
        spf: Verdict::Pass,
        dkim: Verdict::Pass,
        dmarc: Verdict::Pass,
        spam: Verdict::Pass,
        virus: Verdict::Pass,
    }
}

async fn deliver(
    db: &DatabaseConnection,
    app: &apps::Model,
    raw: &[u8],
    (verdicts, source_id): (Verdicts, Option<&str>),
) -> MailOutcome {
    let request = MailRequest {
        target: MailTarget::Environment {
            app_id: app.id,
            environment: AppEnvironment::Staging,
        },
        raw,
        verdicts,
        source_id,
        // A source's own timestamp, so the same source makes the same id.
        received_at: chrono::DateTime::from_timestamp_millis(1_800_000_000_000).unwrap(),
        test: false,
        released_by: None,
    };
    crate::operate_state()
        .mail_intake
        .receive(db, request)
        .await
        .expect("the intake answers")
}

/// The mail tasks queued for `app`, as their `input`.
async fn queued_mail(db: &DatabaseConnection, app: Uuid) -> Vec<Value> {
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT spec FROM agentic_task_queue \
              WHERE spec->>'kind' = 'app_function' AND spec->'payload'->>'app_id' = $1 \
                AND spec->'payload'->>'trigger' = 'mail' AND queue_status = 'queued'",
            [app.to_string().into()],
        ))
        .await
        .expect("read the queue");
    rows.into_iter()
        .map(|row| {
            let spec: Value = row.try_get("", "spec").expect("spec");
            spec["payload"]["input"].clone()
        })
        .collect()
}

#[tokio::test]
async fn an_allowed_sender_starts_the_function_once_however_often_it_is_delivered() {
    use_a_scratch_object_store();
    let t = seeded_tenant().await;
    let app = mailed_app(&t, "mail-once").await;
    let raw = message("pat@costco.com", "Invoice 42");

    let first = deliver(&t.db, &app, &raw, (passing(), Some("ses-1"))).await;
    let MailOutcome::Delivered { id, run_id } = first else {
        panic!("expected Delivered, got {first:?}");
    };
    let again = deliver(&t.db, &app, &raw, (passing(), Some("ses-1"))).await;
    assert_eq!(
        again,
        MailOutcome::Delivered {
            id: id.clone(),
            run_id: run_id.clone()
        },
        "a repeat delivery of the same source id joins the live run"
    );

    let queued = queued_mail(&t.db, app.id).await;
    assert_eq!(queued.len(), 1, "one task, not two: {queued:?}");
    let input = &queued[0];
    assert_eq!(input["_trigger"], "mail");
    assert_eq!(input["mail"]["id"], id.as_str());
    assert_eq!(input["mail"]["from"], "pat@costco.com");
    assert_eq!(input["mail"]["subject"], "Invoice 42");
    assert_eq!(input["mail"]["attachments"][0]["name"], "inv.pdf");
    assert_eq!(input["mail"]["test"], false);
    // the body is in storage under the app's silo, readable by its key
    let silo = oxy_shared::custom_apps_planes::storage::Silo::for_environment(
        app.id,
        &AppEnvironment::Staging,
    );
    let key = input["mail"]["text"]["key"].as_str().expect("a text key");
    let (bytes, _) = oxy_custom_apps::storage::get(&silo, key)
        .await
        .expect("read")
        .expect("stored");
    assert!(String::from_utf8_lossy(&bytes).contains("Please find the invoice."));
    // and no message content rode the task
    assert!(!input.to_string().contains("Please find the invoice."));
}

#[tokio::test]
async fn a_stranger_is_held_outside_the_app_and_released_by_a_person() {
    use_a_scratch_object_store();
    let t = seeded_tenant().await;
    let app = mailed_app(&t, "mail-held").await;
    let raw = message("stranger@evil.test", "Hello");

    let held = deliver(&t.db, &app, &raw, (passing(), Some("ses-2"))).await;
    let MailOutcome::Held { id, reason } = held else {
        panic!("expected Held, got {held:?}");
    };
    assert_eq!(reason, HoldReason::SenderNotAllowed);
    assert!(
        queued_mail(&t.db, app.id).await.is_empty(),
        "nothing queued"
    );

    let metas = oxy_custom_apps::storage::held_mail::list_meta(app.id, &AppEnvironment::Staging)
        .await
        .expect("list");
    assert_eq!(metas.len(), 1);
    // outside the silo: the app's own listing sees nothing of it
    let silo = oxy_shared::custom_apps_planes::storage::Silo::for_environment(
        app.id,
        &AppEnvironment::Staging,
    );
    let page = oxy_custom_apps::storage::list(&silo, None, None, None)
        .await
        .expect("list the silo");
    assert!(page.objects.is_empty(), "{:?}", page.objects);

    let db = &t.db;
    let person = t.guest_id;
    let intake = crate::operate_state().mail_intake;
    let released = intake
        .release(db, (app.id, &AppEnvironment::Staging), &id, person)
        .await
        .expect("release");
    let MailOutcome::Delivered { id: delivered, .. } = released else {
        panic!("expected Delivered, got {released:?}");
    };
    assert_eq!(delivered, id);
    let queued = queued_mail(&t.db, app.id).await;
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0]["mail"]["releasedBy"], person.to_string());
    assert!(
        oxy_custom_apps::storage::held_mail::list_meta(app.id, &AppEnvironment::Staging)
            .await
            .expect("list")
            .is_empty(),
        "a released message is no longer held"
    );
    // releasing it again finds nothing
    let again = intake
        .release(db, (app.id, &AppEnvironment::Staging), &id, person)
        .await;
    assert!(again.is_err(), "{again:?}");
}

#[tokio::test]
async fn a_virus_is_dropped_and_an_app_with_no_mail_function_is_no_such_address() {
    use_a_scratch_object_store();
    let t = seeded_tenant().await;
    let app = mailed_app(&t, "mail-virus").await;
    let infected = Verdicts {
        virus: Verdict::Fail,
        ..passing()
    };
    let raw = message("pat@costco.com", "Invoice");
    assert!(matches!(
        deliver(&t.db, &app, &raw, (infected, Some("ses-3"))).await,
        MailOutcome::Dropped { .. }
    ));
    assert!(queued_mail(&t.db, app.id).await.is_empty());
    assert!(
        oxy_custom_apps::storage::held_mail::list_meta(app.id, &AppEnvironment::Staging)
            .await
            .expect("list")
            .is_empty(),
        "a dropped message is not even held"
    );

    let plain = FunctionSpec {
        name: "plain",
        manifest: json!({ "route": true }),
        js: RECEIVER_JS,
    };
    let other = publish_build(
        &t,
        "mail-none",
        demo_workspace_id(),
        BUILD_ID,
        false,
        &[plain],
    )
    .await
    .app_id;
    let other = app_row(&t.db, other).await;
    assert_eq!(
        deliver(&t.db, &other, &raw, (passing(), None)).await,
        MailOutcome::NoSuchAddress
    );
}

#[tokio::test]
async fn bytes_that_are_not_a_message_are_unreadable_and_store_nothing() {
    use_a_scratch_object_store();
    let t = seeded_tenant().await;
    let app = mailed_app(&t, "mail-bad").await;
    assert_eq!(
        deliver(&t.db, &app, b"not a message at all", (passing(), None)).await,
        MailOutcome::Unreadable
    );
    assert!(queued_mail(&t.db, app.id).await.is_empty());
    let _ = Utc::now();
}

/// A mail function with `route` as given (`None`: the manifest does not say), published to production.
async fn mail_app_serving(t: &Tenant, slug: &str, route: Option<bool>) {
    let mut manifest = receiver().manifest;
    if let Some(route) = route {
        manifest["route"] = json!(route);
    }
    let function = FunctionSpec {
        name: "receive",
        manifest,
        js: RECEIVER_JS,
    };
    publish_build(t, slug, demo_workspace_id(), BUILD_ID, true, &[function]).await;
}

/// What `/fn/receive` answers a browser that posts a body shaped like a delivered mail.
async fn forged_mail_call(t: &Tenant, slug: &str) -> crate::custom_app_functions_fixture::FnCall {
    let forged =
        json!({ "_trigger": "mail", "mail": { "id": "m_forged", "from": "boss@costco.com" } });
    call_function_in(&t.org_slug, slug, "receive", forged).await
}

#[tokio::test]
async fn a_mail_function_is_not_served_at_fn_unless_it_says_route_true() {
    use_a_scratch_object_store();
    let t = seeded_tenant().await;
    mail_app_serving(&t, "mail-no-route", None).await;
    mail_app_serving(&t, "mail-route-false", Some(false)).await;
    mail_app_serving(&t, "mail-route-true", Some(true)).await;

    // Not saying `route` is the refusal an explicit `route: false` gives.
    let unsaid = forged_mail_call(&t, "mail-no-route").await;
    assert_eq!(
        unsaid.status,
        axum::http::StatusCode::NOT_FOUND,
        "{}",
        unsaid.raw
    );
    assert!(
        unsaid.raw.contains("FunctionRouteDisabled"),
        "{}",
        unsaid.raw
    );
    let explicit = forged_mail_call(&t, "mail-route-false").await;
    assert_eq!(explicit.status, unsaid.status);
    assert!(
        explicit.raw.contains("FunctionRouteDisabled"),
        "{}",
        explicit.raw
    );

    // Saying `route: true` is the author's choice to be called, and it is served.
    let served = forged_mail_call(&t, "mail-route-true").await;
    assert_eq!(served.status, axum::http::StatusCode::OK, "{}", served.raw);
}
