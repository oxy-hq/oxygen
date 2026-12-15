//! A frontline device's own token, through the real stack: minted from the
//! kiosk cookie and nothing else, refused by every route but the custom-app
//! function route, and refused there for any app it was not granted, any
//! other org's app and any environment but production — and dead the moment
//! its device is revoked or re-enrolled.
//!
//! The threat reasoning is `oxy_authn::frontline_device_token`'s. The
//! function-route admission past these refusals (a function's `devices` opt-in,
//! `ctx.user`) runs a real build: `oxy-api-custom-apps`'s
//! `custom_app_functions_device`.

use axum::http::StatusCode;
use entity::org_kiosk_devices;
use oxy_api_frontline::frontline_device_sync::set_device_apps;
use oxy_api_frontline::frontline_devices::{
    NewDevice, bind_with_token, create, reenrol_link, revoke,
};
use sea_orm::{ActiveModelTrait, ActiveValue, DatabaseConnection};
use serde_json::json;
use uuid::Uuid;

use super::deactivated_owner::function_surface;
use super::stack::{flat_api, published_app};
use super::{call, fixture, seed_org, seed_workspace_in};

/// A device of `org_id`, bound; its `oxy_kiosk` cookie value.
async fn bound_device(db: &DatabaseConnection, org_id: Uuid, name: &str) -> (Uuid, String) {
    let (row, link) = create(
        db,
        org_id,
        NewDevice {
            name,
            ..Default::default()
        },
    )
    .await
    .expect("create device");
    let (_, cookie) = bind_with_token(db, &link).await.expect("bind device");
    (row.id, cookie)
}

/// `POST /api/frontline/device/token` with the kiosk cookie; the token.
async fn mint(cookie: &str) -> String {
    let (status, body) = call(
        flat_api(),
        "POST",
        "/frontline/device/token",
        &[("cookie", &format!("oxy_kiosk={cookie}"))],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["token_type"], "Bearer");
    let expires_in = body["expires_in"].as_i64().expect("expires_in");
    assert!(
        (1..=15 * 60).contains(&expires_in),
        "fifteen minutes at most: {expires_in}"
    );
    assert!(body["expires_at"].is_string());
    body["token"].as_str().expect("token").to_string()
}

async fn fn_call(
    org_slug: &str,
    app_slug: &str,
    token: &str,
    extra: &[(&str, &str)],
) -> StatusCode {
    let bearer = format!("Bearer {token}");
    let mut headers = vec![("authorization", bearer.as_str())];
    headers.extend_from_slice(extra);
    call(
        function_surface(),
        "POST",
        &format!("/customer-apps/{org_slug}/{app_slug}/fn/sync"),
        &headers,
        Some(json!({})),
    )
    .await
    .0
}

async fn org_slug(db: &DatabaseConnection, org_id: Uuid) -> String {
    use sea_orm::EntityTrait;
    entity::organizations::Entity::find_by_id(org_id)
        .one(db)
        .await
        .expect("org")
        .expect("org row")
        .slug
}

/// The token is minted from the device's cookie and nothing else: no cookie,
/// a forged one, or a revoked device's answer 401 with no token.
#[tokio::test]
async fn only_a_bound_devices_cookie_mints_a_token() {
    let f = fixture().await;
    let (device, cookie) = bound_device(&f.db, f.org_id, "Front till").await;
    let token = mint(&cookie).await;
    assert!(token.starts_with("oxy_dvc_"));

    let refused = |headers: Vec<(&'static str, String)>| async move {
        let headers: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
        call(
            flat_api(),
            "POST",
            "/frontline/device/token",
            &headers,
            None,
        )
        .await
        .0
    };
    assert_eq!(refused(vec![]).await, StatusCode::UNAUTHORIZED);
    // A person's session is not a device.
    assert_eq!(
        refused(vec![("cookie", f.cookie.clone())]).await,
        StatusCode::UNAUTHORIZED
    );
    // A device token is not a device either: it cannot renew itself.
    assert_eq!(
        refused(vec![("authorization", format!("Bearer {token}"))]).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        refused(vec![("cookie", format!("oxy_kiosk={device}.forged"))]).await,
        StatusCode::UNAUTHORIZED
    );
    assert!(revoke(&f.db, f.org_id, device).await.expect("revoke"));
    assert_eq!(
        refused(vec![("cookie", format!("oxy_kiosk={cookie}"))]).await,
        StatusCode::UNAUTHORIZED
    );
}

/// Every route but the function route reads the device token as an unknown
/// bearer: org admin, frontline worker and device management, the roster and
/// the PIN login, the org list. Not refused one by one — none of them can
/// read it.
#[tokio::test]
async fn a_device_token_reaches_no_org_admin_frontline_or_person_route() {
    let f = fixture().await;
    let (device, cookie) = bound_device(&f.db, f.org_id, "Front till").await;
    let token = mint(&cookie).await;
    let bearer = format!("Bearer {token}");
    let org = f.org_id;
    let org_slug = org_slug(&f.db, org).await;
    let routes: Vec<(&str, String, Option<serde_json::Value>)> = vec![
        ("GET", format!("/orgs/{org}/frontline/devices"), None),
        (
            "POST",
            format!("/orgs/{org}/frontline/devices"),
            Some(json!({ "name": "Rogue till" })),
        ),
        (
            "DELETE",
            format!("/orgs/{org}/frontline/devices/{device}"),
            None,
        ),
        (
            "PUT",
            format!("/orgs/{org}/frontline/devices/{device}/apps"),
            Some(json!({ "apps": [] })),
        ),
        ("GET", format!("/orgs/{org}/frontline/workers"), None),
        (
            "POST",
            format!("/orgs/{org}/frontline/workers"),
            Some(json!({ "name": "Rogue", "identifier": "rogue", "pin": "4826" })),
        ),
        ("GET", format!("/orgs/{org}/members"), None),
        ("GET", "/orgs".to_string(), None),
        (
            "POST",
            "/frontline/login".to_string(),
            Some(json!({ "org": org_slug, "identifier": "anyone", "pin": "1234" })),
        ),
    ];
    for (method, uri, body) in routes {
        let (status, _) = call(
            flat_api(),
            method,
            &uri,
            &[("authorization", bearer.as_str())],
            body,
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}");
    }
    // The roster answers every caller without a kiosk cookie with an empty
    // list rather than a 401 (a picker that never loads reads the same); the
    // device token is such a caller and learns no name.
    let (status, body) = call(
        flat_api(),
        "GET",
        &format!("/frontline/roster?org={org_slug}"),
        &[("authorization", bearer.as_str())],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["staff"], json!([]), "{body}");
}

/// At the function route: an ungranted app, another org's app and a
/// non-production environment are each refused before any function is
/// looked up, and a granted app is admitted past the gate (its missing build
/// is the run's 404, not the gate's).
#[tokio::test]
async fn the_function_route_admits_a_device_only_to_its_granted_apps_in_production() {
    let f = fixture().await;
    let slug = org_slug(&f.db, f.org_id).await;
    let granted = published_app(&f.db, f.org_id, f.workspace_id).await;
    let ungranted = published_app(&f.db, f.org_id, f.workspace_id).await;
    let (device, cookie) = bound_device(&f.db, f.org_id, "Front till").await;
    set_device_apps(&f.db, f.org_id, device, &[granted.id], None)
        .await
        .expect("grant");
    let token = mint(&cookie).await;

    assert_eq!(
        fn_call(&slug, &ungranted.slug, &token, &[]).await,
        StatusCode::NOT_FOUND,
        "an app the device was not granted"
    );
    assert_eq!(
        fn_call(&slug, "no-such-app", &token, &[]).await,
        StatusCode::NOT_FOUND,
        "an app that does not exist answers the same"
    );
    assert_eq!(
        fn_call(
            &slug,
            &granted.slug,
            &token,
            &[("x-oxy-app-env", "staging")]
        )
        .await,
        StatusCode::NOT_FOUND,
        "a device calls production only"
    );
    // Past the gate: the granted app has no build, so the run answers it.
    let past = fn_call(&slug, &granted.slug, &token, &[]).await;
    assert_ne!(past, StatusCode::UNAUTHORIZED);
    assert_ne!(
        past,
        StatusCode::FORBIDDEN,
        "the gate admitted the granted app"
    );

    // An app nobody published is no device's to call, granted or not.
    let unpublished = published_app(&f.db, f.org_id, f.workspace_id).await;
    {
        entity::apps::ActiveModel {
            id: ActiveValue::Set(unpublished.id),
            published_at: ActiveValue::Set(None),
            ..Default::default()
        }
        .update(&f.db)
        .await
        .expect("unpublish");
    }
    set_device_apps(&f.db, f.org_id, device, &[granted.id, unpublished.id], None)
        .await
        .expect("grant both");
    assert_eq!(
        fn_call(&slug, &unpublished.slug, &token, &[]).await,
        StatusCode::NOT_FOUND,
        "an unpublished app"
    );

    // Another org's device, granted an app of its own org, is refused this
    // org's app — even one of the same slug shape — with the same 404.
    let other_org = seed_org(&f.db).await;
    let other_ws = seed_workspace_in(&f.db, other_org).await;
    let theirs = published_app(&f.db, other_org, other_ws).await;
    let (foreign, foreign_cookie) = bound_device(&f.db, other_org, "Their till").await;
    set_device_apps(&f.db, other_org, foreign, &[theirs.id], None)
        .await
        .expect("grant theirs");
    let foreign_token = mint(&foreign_cookie).await;
    assert_eq!(
        fn_call(&slug, &granted.slug, &foreign_token, &[]).await,
        StatusCode::NOT_FOUND,
        "a device of another org"
    );
    // And a grant row naming another org's app cannot be written at all.
    assert!(
        set_device_apps(&f.db, other_org, foreign, &[granted.id], None)
            .await
            .is_err()
    );
}

/// A revoke, a re-enrol (a new secret on the row) and an edited or garbage
/// token each turn the next call into a 401 — the token table that does not
/// exist has nothing to clear.
#[tokio::test]
async fn revoke_and_re_enrol_kill_the_token_on_its_next_call() {
    let f = fixture().await;
    let slug = org_slug(&f.db, f.org_id).await;
    let app = published_app(&f.db, f.org_id, f.workspace_id).await;

    // Re-enrol: binding a new link writes a new `secret_hash`. Written
    // directly here so this holds whatever enrol route does it.
    let (device, cookie) = bound_device(&f.db, f.org_id, "Front till").await;
    set_device_apps(&f.db, f.org_id, device, &[app.id], None)
        .await
        .expect("grant");
    let token = mint(&cookie).await;
    assert_ne!(
        fn_call(&slug, &app.slug, &token, &[]).await,
        StatusCode::UNAUTHORIZED
    );
    org_kiosk_devices::ActiveModel {
        id: ActiveValue::Set(device),
        secret_hash: ActiveValue::Set(Some("0".repeat(64))),
        ..Default::default()
    }
    .update(&f.db)
    .await
    .expect("rotate the secret");
    assert_eq!(
        fn_call(&slug, &app.slug, &token, &[]).await,
        StatusCode::UNAUTHORIZED,
        "a re-enrolled device's old token"
    );

    // Revoke.
    let (device, cookie) = bound_device(&f.db, f.org_id, "Drive-thru").await;
    set_device_apps(&f.db, f.org_id, device, &[app.id], None)
        .await
        .expect("grant");
    let token = mint(&cookie).await;
    assert!(revoke(&f.db, f.org_id, device).await.expect("revoke"));
    assert_eq!(
        fn_call(&slug, &app.slug, &token, &[]).await,
        StatusCode::UNAUTHORIZED,
        "a revoked device's token"
    );

    // Garbage, and a token re-pointed at another device.
    assert_eq!(
        fn_call(&slug, &app.slug, "oxy_dvc_garbage", &[]).await,
        StatusCode::UNAUTHORIZED
    );
    let edited = token.replacen(
        &device.simple().to_string(),
        &Uuid::new_v4().simple().to_string(),
        1,
    );
    assert_eq!(
        fn_call(&slug, &app.slug, &edited, &[]).await,
        StatusCode::UNAUTHORIZED
    );
}

/// The re-enrol path an admin actually takes (`reenrol_link`, then the new
/// tablet binding it), not a hand-written secret: until the link is bound the
/// old install's token keeps working; once it is, that token and the old
/// cookie are both dead, and the new install's cookie mints a working token.
#[tokio::test]
async fn a_re_enrol_bind_kills_the_old_install_token() {
    let f = fixture().await;
    let slug = org_slug(&f.db, f.org_id).await;
    let app = published_app(&f.db, f.org_id, f.workspace_id).await;
    let (device, old_cookie) = bound_device(&f.db, f.org_id, "Front till").await;
    set_device_apps(&f.db, f.org_id, device, &[app.id], None)
        .await
        .expect("grant");
    let old_token = mint(&old_cookie).await;

    let (_, link) = reenrol_link(&f.db, f.org_id, device)
        .await
        .expect("re-enrol link");
    assert_ne!(
        fn_call(&slug, &app.slug, &old_token, &[]).await,
        StatusCode::UNAUTHORIZED,
        "an unused re-enrol link changes nothing on the counter"
    );

    let (rebound, new_cookie) = bind_with_token(&f.db, &link)
        .await
        .expect("bind the re-enrol link");
    assert_eq!(rebound.id, device, "the same device row carries on");
    assert_eq!(
        fn_call(&slug, &app.slug, &old_token, &[]).await,
        StatusCode::UNAUTHORIZED,
        "the old install's token after the re-enrol bind"
    );
    let (status, _) = call(
        flat_api(),
        "POST",
        "/frontline/device/token",
        &[("cookie", &format!("oxy_kiosk={old_cookie}"))],
        None,
    )
    .await;
    assert_ne!(
        status,
        StatusCode::OK,
        "the old install's cookie mints nothing"
    );

    let new_token = mint(&new_cookie).await;
    assert_ne!(
        fn_call(&slug, &app.slug, &new_token, &[]).await,
        StatusCode::UNAUTHORIZED,
        "the new install's token"
    );
}
