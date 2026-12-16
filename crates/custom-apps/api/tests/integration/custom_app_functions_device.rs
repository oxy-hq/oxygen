//! A frontline device's call, end to end through a published app: the real
//! gate, the real isolate, the invocation row.
//!
//! The device's token (`oxy_authn::frontline_device_token`) reaches a function
//! only when the function declared `"devices": true` — a function that did not
//! is refused before anything runs — and inside the run `ctx.user` is the
//! device: `kind: "device"`, its id, location and org, no email, no name, no
//! role, no teams, its own location as reach. The run's invocation row is keyed
//! on the device's id. What the token is refused elsewhere is `oxy-server`'s
//! `token_auth::device_token`.

use axum::http::StatusCode;
use chrono::Utc;
use entity::{locations, org_kiosk_device_apps, org_kiosk_devices};
use sea_orm::{ActiveModelTrait, ActiveValue, DatabaseConnection};
use serde_json::json;
use uuid::Uuid;

use crate::common::demo_workspace_id;
use crate::custom_app_functions_fixture::{
    FunctionSpec, ORG_SLUG, call_function_with, invocations, publish_app, seeded_tenant,
};

const APP: &str = "fn-device";

/// Answers what the function was told about its caller, and what it may not
/// do as a device.
const WHO_JS: &str = r#"
export default async (req, ctx) => {
  let called = "allowed";
  try {
    await ctx.apps.call("other", "fn", {});
  } catch (e) {
    called = String(e && e.message || e);
  }
  return Response.json({ user: ctx.user, called });
};
"#;

fn functions() -> Vec<FunctionSpec> {
    vec![
        FunctionSpec {
            name: "sync",
            manifest: json!({ "route": true, "devices": true }),
            js: WHO_JS,
        },
        FunctionSpec {
            name: "people-only",
            manifest: json!({ "route": true }),
            js: WHO_JS,
        },
    ]
}

/// A bound device of `org_id` at a new location, granted `app_id`; its id,
/// location and a fresh token minted from its row's secret, as
/// `POST /api/frontline/device/token` mints it.
async fn granted_device(
    db: &DatabaseConnection,
    org_id: Uuid,
    app_id: Uuid,
) -> (Uuid, Uuid, String) {
    let now = Utc::now();
    let location = seed_location(db, org_id).await;
    let secret_hash = "ab".repeat(32);
    let device = seed_bound_device(db, org_id, location, &secret_hash).await;
    org_kiosk_device_apps::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        device_id: ActiveValue::Set(device),
        app_id: ActiveValue::Set(app_id),
        granted_by: ActiveValue::Set(None),
        created_at: ActiveValue::Set(now.into()),
    }
    .insert(db)
    .await
    .expect("grant the app");
    let token = oxy_authn::frontline_device_token::mint(
        &oxy_platform::secrets::get_encryption_key(),
        device,
        &secret_hash,
        now,
    )
    .token;
    (device, location, token)
}

/// A new open store of `org_id`, "Clovis".
async fn seed_location(db: &DatabaseConnection, org_id: Uuid) -> Uuid {
    let now = Utc::now();
    let location = Uuid::new_v4();
    locations::ActiveModel {
        id: ActiveValue::Set(location),
        org_id: ActiveValue::Set(org_id),
        name: ActiveValue::Set("Clovis".into()),
        status: ActiveValue::Set("open".into()),
        timezone: ActiveValue::Set("UTC".into()),
        external_id: ActiveValue::Set(None),
        parent_id: ActiveValue::Set(None),
        kind: ActiveValue::Set(Some("store".into())),
        created_at: ActiveValue::Set(now.into()),
        updated_at: ActiveValue::Set(now.into()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed location");
    location
}

/// A device of `org_id` bound at `location`, whose row holds `secret_hash`.
async fn seed_bound_device(
    db: &DatabaseConnection,
    org_id: Uuid,
    location: Uuid,
    secret_hash: &str,
) -> Uuid {
    let now = Utc::now();
    let device = Uuid::new_v4();
    org_kiosk_devices::ActiveModel {
        id: ActiveValue::Set(device),
        org_id: ActiveValue::Set(org_id),
        name: ActiveValue::Set("Front till".into()),
        return_to: ActiveValue::Set(None),
        enrol_token_hash: ActiveValue::Set(None),
        enrol_expires_at: ActiveValue::Set(None),
        secret_hash: ActiveValue::Set(Some(secret_hash.to_string())),
        created_by: ActiveValue::Set(None),
        created_at: ActiveValue::Set(now.into()),
        bound_at: ActiveValue::Set(Some(now.into())),
        last_seen_at: ActiveValue::Set(None),
        revoked_at: ActiveValue::Set(None),
        location_id: ActiveValue::Set(Some(location)),
        idle_timeout_seconds: ActiveValue::Set(None),
        // The function route reads the token, not the key: this seed mints
        // its token straight from the secret, as the mint does once the key's
        // proof has been checked (`token_auth/device_token.rs` covers that).
        public_key: ActiveValue::Set(None),
        key_id: ActiveValue::Set(None),
        key_alg: ActiveValue::Set(None),
        key_bound_at: ActiveValue::Set(None),
    }
    .insert(db)
    .await
    .expect("seed device");
    device
}

#[tokio::test]
async fn a_device_runs_an_opted_in_function_and_is_told_it_is_a_device() {
    let t = seeded_tenant().await;
    let published = publish_app(&t, APP, demo_workspace_id(), &functions()).await;
    let (device, location, token) = granted_device(&t.db, t.org_id, published.app_id).await;
    let bearer = format!("Bearer {token}");

    let call = call_function_with(
        ORG_SLUG,
        APP,
        "sync",
        json!({}),
        &[("authorization", bearer.as_str())],
    )
    .await;
    assert_eq!(call.status, StatusCode::OK, "stream: {}", call.raw);
    let data = call.frame("data").unwrap_or_else(|| panic!("{}", call.raw));
    let (d, o, l) = (
        device.to_string(),
        t.org_id.to_string(),
        location.to_string(),
    );
    // The whole `ctx.user`, as the isolate hands it to the function (with the
    // legacy `org_id` alias `__buildCtx` adds).
    assert_eq!(
        data["user"],
        json!({
            "id": d,
            "email": null,
            "orgId": o,
            "org_id": o,
            "teams": [],
            "kind": "device",
            "device": { "id": d, "locationId": l, "orgId": o, "name": "Front till" },
            "reach": { "everywhere": false, "via": null, "locations": [l] }
        }),
        "stream: {}",
        call.raw
    );
    // A device's run may not call another app.
    let called = data["called"].as_str().expect("called");
    assert!(
        called.contains("CapabilityMissing") || called.contains("capability"),
        "ctx.apps.call must be refused to a device: {called}"
    );

    // The invocation row: a route run, keyed on the device — never attributed
    // to a person.
    let rows = invocations(&t.db, published.app_id, "sync").await;
    let seen: Vec<_> = rows
        .iter()
        .map(|r| (r.mode.as_str(), r.status.as_str(), r.user_id))
        .collect();
    assert_eq!(seen, vec![("route", "success", Some(device))]);
}

/// A function that did not declare `devices` refuses the device before it
/// runs: no invocation row is written.
#[tokio::test]
async fn a_function_without_the_opt_in_refuses_a_device_before_it_runs() {
    let t = seeded_tenant().await;
    let published = publish_app(&t, APP, demo_workspace_id(), &functions()).await;
    let (_, _, token) = granted_device(&t.db, t.org_id, published.app_id).await;
    let bearer = format!("Bearer {token}");

    let call = call_function_with(
        ORG_SLUG,
        APP,
        "people-only",
        json!({}),
        &[("authorization", bearer.as_str())],
    )
    .await;
    assert_eq!(call.status, StatusCode::FORBIDDEN, "{}", call.raw);
    assert!(call.raw.contains("FunctionNotForDevices"), "{}", call.raw);
    assert!(
        invocations(&t.db, published.app_id, "people-only")
            .await
            .is_empty()
    );
}

/// The same app, opted-in function and all, refuses a device it was not
/// granted to — with the gate's 404, before the function's opt-in is read.
#[tokio::test]
async fn an_ungranted_device_is_refused_an_opted_in_function() {
    let t = seeded_tenant().await;
    let published = publish_app(&t, APP, demo_workspace_id(), &functions()).await;
    let other = publish_app(&t, "fn-device-other", demo_workspace_id(), &functions()).await;
    // Granted the other app, not this one.
    let (_, _, token) = granted_device(&t.db, t.org_id, other.app_id).await;
    let bearer = format!("Bearer {token}");
    let call = call_function_with(
        ORG_SLUG,
        APP,
        "sync",
        json!({}),
        &[("authorization", bearer.as_str())],
    )
    .await;
    assert_eq!(call.status, StatusCode::NOT_FOUND, "{}", call.raw);
    assert!(
        invocations(&t.db, published.app_id, "sync")
            .await
            .is_empty()
    );
}

/// The till's outbox retries: the same `Idempotency-Key` twice from the same
/// device runs the function once and answers the second call from the first.
#[tokio::test]
async fn a_device_retrying_with_one_idempotency_key_runs_once() {
    let t = seeded_tenant().await;
    let published = publish_app(&t, APP, demo_workspace_id(), &functions()).await;
    let (_, _, token) = granted_device(&t.db, t.org_id, published.app_id).await;
    let bearer = format!("Bearer {token}");
    let headers = [
        ("authorization", bearer.as_str()),
        ("idempotency-key", "sale-0001"),
    ];
    for _ in 0..2 {
        let call = call_function_with(ORG_SLUG, APP, "sync", json!({ "sale": 1 }), &headers).await;
        assert_eq!(call.status, StatusCode::OK, "{}", call.raw);
    }
    assert_eq!(
        invocations(&t.db, published.app_id, "sync").await.len(),
        1,
        "one run for one key"
    );
}
