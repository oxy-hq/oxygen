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
use entity::{
    locations, org_kiosk_device_apps, org_kiosk_devices, org_members, org_role_members, org_roles,
    users,
};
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

/// Reads all three `ctx.org` ops, answering each one's result or its refusal.
const ROSTER_JS: &str = r#"
export default async (req, ctx) => {
  const out = {};
  for (const op of ["people", "places", "assignments"]) {
    try {
      out[op] = await ctx.org[op]();
    } catch (e) {
      out[op] = { error: String(e && e.message || e) };
    }
  }
  return Response.json(out);
};
"#;

fn functions() -> Vec<FunctionSpec> {
    vec![
        FunctionSpec {
            name: "roster",
            manifest: json!({ "route": true, "devices": true, "org": { "read": true } }),
            js: ROSTER_JS,
        },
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
    let location = place(db, org_id, "Clovis").await;
    let (device, token) = device_at(db, org_id, app_id, Some(location)).await;
    (device, location, token)
}

/// A new location of `org_id`.
async fn place(db: &DatabaseConnection, org_id: Uuid, name: &str) -> Uuid {
    let now = Utc::now();
    let location = Uuid::new_v4();
    locations::ActiveModel {
        id: ActiveValue::Set(location),
        org_id: ActiveValue::Set(org_id),
        name: ActiveValue::Set(name.into()),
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

/// A bound device of `org_id` placed at `location` (or nowhere), granted
/// `app_id`; its id and a fresh token.
async fn device_at(
    db: &DatabaseConnection,
    org_id: Uuid,
    app_id: Uuid,
    location: Option<Uuid>,
) -> (Uuid, String) {
    let now = Utc::now();
    let secret_hash = "ab".repeat(32);
    let device = seed_device(db, org_id, location, &secret_hash).await;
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
    (device, token)
}

/// A bound device row of `org_id` placed at `location` (or nowhere), whose
/// row holds `secret_hash`; its id.
async fn seed_device(
    db: &DatabaseConnection,
    org_id: Uuid,
    location: Option<Uuid>,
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
        location_id: ActiveValue::Set(location),
        idle_timeout_seconds: ActiveValue::Set(None),
        // The function route reads the token, not the key: `device_at` mints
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
            "reach": { "everywhere": false, "via": null, "locations": [l] },
            "positions": []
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

/// An org member named `name`, so in every app's audience.
async fn member(db: &DatabaseConnection, org_id: Uuid, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    users::ActiveModel {
        id: ActiveValue::Set(id),
        email: ActiveValue::Set(Some(format!("{}@example.com", id.simple()))),
        name: ActiveValue::Set(name.into()),
        picture: ActiveValue::Set(None),
        email_verified: ActiveValue::Set(false),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed user");
    org_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        org_id: ActiveValue::Set(org_id),
        user_id: ActiveValue::Set(id),
        role: ActiveValue::Set(org_members::OrgRole::Member),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed membership");
    id
}

/// A role of `org_id` with `scope` (`location` or `franchisor`).
async fn role(db: &DatabaseConnection, org_id: Uuid, scope: &str) -> Uuid {
    let id = Uuid::new_v4();
    let now = Utc::now();
    org_roles::ActiveModel {
        id: ActiveValue::Set(id),
        org_id: ActiveValue::Set(org_id),
        name: ActiveValue::Set(format!("{scope}-{}", id.simple())),
        scope: ActiveValue::Set(scope.into()),
        created_at: ActiveValue::Set(now.into()),
        updated_at: ActiveValue::Set(now.into()),
    }
    .insert(db)
    .await
    .expect("seed role");
    id
}

/// `user` holds `role_id` at `location` (`None`: org-wide).
async fn holds(
    db: &DatabaseConnection,
    org_id: Uuid,
    user: Uuid,
    role_id: Uuid,
    location: Option<Uuid>,
) {
    org_role_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        org_id: ActiveValue::Set(org_id),
        role_id: ActiveValue::Set(role_id),
        user_id: ActiveValue::Set(user),
        location_id: ActiveValue::Set(location),
        supervisor_id: ActiveValue::Set(None),
        created_at: ActiveValue::Set(Utc::now().into()),
    }
    .insert(db)
    .await
    .expect("seed assignment");
}

/// `(user_id, location_id)` of each assignment `ctx.org.assignments()`
/// answered, sorted.
fn assignment_pairs(v: &serde_json::Value) -> Vec<(String, Option<String>)> {
    let mut pairs: Vec<_> = v["assignments"]
        .as_array()
        .unwrap_or_else(|| panic!("assignments: {v}"))
        .iter()
        .map(|a| {
            (
                a["user_id"].as_str().unwrap_or_default().to_string(),
                a["location_id"].as_str().map(str::to_string),
            )
        })
        .collect();
    pairs.sort();
    pairs
}

/// The ids `ctx.org.places()` answered, sorted.
fn place_ids(v: &serde_json::Value) -> Vec<String> {
    let mut ids: Vec<String> = v["places"]
        .as_array()
        .unwrap_or_else(|| panic!("places: {v}"))
        .iter()
        .map(|p| p["id"].as_str().unwrap_or_default().to_string())
        .collect();
    ids.sort();
    ids
}

/// The `roster` function's `data` frame, called with a device's `token` or,
/// without one, as the guest Owner.
async fn roster_as(token: Option<&str>) -> serde_json::Value {
    let bearer = token.map(|t| format!("Bearer {t}"));
    let headers: Vec<(&str, &str)> = bearer
        .iter()
        .map(|b| ("authorization", b.as_str()))
        .collect();
    let call = call_function_with(ORG_SLUG, APP, "roster", json!({}), &headers).await;
    assert_eq!(call.status, StatusCode::OK, "{}", call.raw);
    call.frame("data")
        .cloned()
        .unwrap_or_else(|| panic!("{}", call.raw))
}

/// The refusal an op answered, or `""` when it was not refused.
fn refusal(v: &serde_json::Value) -> &str {
    v["error"].as_str().unwrap_or_default()
}

/// Edge-authorization P0 through the real gate and isolate: a device at
/// Clovis reads Clovis's place, the assignments at Clovis and the org-wide
/// ones of the people rostered there, and is refused `people()`; it reads
/// nothing of Fresno. A device placed nowhere is refused every `ctx.org`
/// read. A person calling the same function reads the whole org, as before.
#[tokio::test]
async fn a_device_reads_its_own_store_roster_and_nothing_else_of_the_org() {
    let t = seeded_tenant().await;
    let published = publish_app(&t, APP, demo_workspace_id(), &functions()).await;
    let (_, clovis, token) = granted_device(&t.db, t.org_id, published.app_id).await;
    let fresno = place(
        &t.db,
        t.org_id,
        &format!("Fresno {}", Uuid::new_v4().simple()),
    )
    .await;
    let crew = role(&t.db, t.org_id, "location").await;
    let area = role(&t.db, t.org_id, "franchisor").await;
    // Maria: crew at Clovis and an org-wide area manager. Ana: crew at Fresno
    // and org-wide. Neither the device nor its read knows anyone else here.
    let maria = member(&t.db, t.org_id, "Maria").await;
    holds(&t.db, t.org_id, maria, crew, Some(clovis)).await;
    holds(&t.db, t.org_id, maria, area, None).await;
    let ana = member(&t.db, t.org_id, "Ana").await;
    holds(&t.db, t.org_id, ana, crew, Some(fresno)).await;
    holds(&t.db, t.org_id, ana, area, None).await;
    let (m, c, f) = (maria.to_string(), clovis.to_string(), fresno.to_string());

    let data = roster_as(Some(&token)).await;
    assert!(
        refusal(&data["people"]).contains("OrgCapabilityMissing"),
        "people() stays refused to a device: {}",
        data["people"]
    );
    assert_eq!(place_ids(&data["places"]), [c.as_str()]);
    assert_eq!(data["places"]["total"], 1);
    assert_eq!(
        assignment_pairs(&data["assignments"]),
        [(m.clone(), None), (m.clone(), Some(c.clone()))],
        "Clovis's rows and Maria's org-wide one; nothing of Ana or Fresno"
    );

    // Placed nowhere: refused, never widened to the org.
    let (_, unplaced) = device_at(&t.db, t.org_id, published.app_id, None).await;
    let data = roster_as(Some(&unplaced)).await;
    for op in ["people", "places", "assignments"] {
        assert!(
            refusal(&data[op]).contains("OrgCapabilityMissing"),
            "{op} on a device with no location: {}",
            data[op]
        );
    }
    for op in ["places", "assignments"] {
        assert!(refusal(&data[op]).contains("no location"), "{}", data[op]);
    }

    // A person (the guest Owner) on the same function: the whole org.
    let data = roster_as(None).await;
    assert!(data["people"]["people"].is_array(), "{}", data["people"]);
    let places = place_ids(&data["places"]);
    assert!(places.contains(&c) && places.contains(&f), "{places:?}");
    let pairs = assignment_pairs(&data["assignments"]);
    for pair in [
        (m.clone(), Some(c.clone())),
        (m.clone(), None),
        (ana.to_string(), Some(f.clone())),
        (ana.to_string(), None),
    ] {
        assert!(pairs.contains(&pair), "{pair:?} in {pairs:?}");
    }
}
