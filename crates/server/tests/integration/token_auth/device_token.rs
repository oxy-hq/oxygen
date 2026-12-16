//! A frontline device's own token, through the real stack: minted from the
//! kiosk cookie **and** a request signed by the key the device enrolled at
//! bind, refused by every route but the custom-app function route, and
//! refused there for any app it was not granted, any other org's app and any
//! environment but production — and dead the moment its device is revoked or
//! re-enrolled.
//!
//! The threat reasoning is `oxy_authn::frontline_device_token`'s and
//! `oxy_authn::frontline_device_key`'s. The function-route admission past
//! these refusals (a function's `devices` opt-in, `ctx.user`) runs a real
//! build: `oxy-api-custom-apps`'s `custom_app_functions_device`.
//!
//! Device keys are generated per test and never written down.

use aws_lc_rs::encoding::AsDer;
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use entity::org_kiosk_devices;
use oxy_api_frontline::frontline_device_sync::set_device_apps;
use oxy_api_frontline::frontline_devices::{
    NewDevice, bind_with_token_and_key, create, reenrol_link, revoke,
};
use oxy_authn::frontline_device_key::{DevicePublicKey, signing_input};
use sea_orm::{ActiveModelTrait, ActiveValue, DatabaseConnection};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use super::deactivated_owner::function_surface;
use super::stack::{flat_api, published_app};
use super::{call, fixture, seed_org, seed_workspace_in};

/// A till's key pair, made for one test: what Android Keystore holds on a
/// real one.
struct TillKey(EcdsaKeyPair);

impl TillKey {
    fn new() -> Self {
        Self(EcdsaKeyPair::generate(&ECDSA_P256_SHA256_ASN1_SIGNING).expect("generate"))
    }

    /// The public half as the bind form carries it: base64url of the SPKI.
    fn public_b64(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.0.public_key().as_der().expect("spki").as_ref())
    }

    fn public(&self) -> DevicePublicKey {
        DevicePublicKey::parse(&self.public_b64()).expect("a P-256 key")
    }

    /// The mint body `{ts, nonce, sig}` for `device` at `ts`.
    fn proof_at(&self, device: Uuid, ts: i64, nonce: &str) -> Value {
        let sig = self
            .0
            .sign(&SystemRandom::new(), &signing_input(device, ts, nonce))
            .expect("sign");
        json!({ "ts": ts, "nonce": nonce, "sig": URL_SAFE_NO_PAD.encode(sig.as_ref()) })
    }

    /// A fresh proof: now, a new nonce.
    fn proof(&self, device: Uuid) -> Value {
        self.proof_at(device, chrono::Utc::now().timestamp(), &nonce())
    }
}

fn nonce() -> String {
    Uuid::new_v4().simple().to_string()
}

/// A device of `org_id`, bound with a key of its own; its id, its `oxy_kiosk`
/// cookie value and the key.
async fn bound_device(
    db: &DatabaseConnection,
    org_id: Uuid,
    name: &str,
) -> (Uuid, String, TillKey) {
    let key = TillKey::new();
    let (id, cookie) = bound_with(db, org_id, name, Some(&key)).await;
    (id, cookie, key)
}

/// A device of `org_id` bound with `key`, or with none as a browser's confirm
/// page binds it.
async fn bound_with(
    db: &DatabaseConnection,
    org_id: Uuid,
    name: &str,
    key: Option<&TillKey>,
) -> (Uuid, String) {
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
    let public = key.map(TillKey::public);
    let (_, cookie) = bind_with_token_and_key(db, &link, public.as_ref())
        .await
        .expect("bind device");
    (row.id, cookie)
}

/// `POST /api/frontline/device/token` with the kiosk cookie and `body`.
async fn mint_call(cookie: &str, body: Option<Value>) -> (StatusCode, Value) {
    call(
        flat_api(),
        "POST",
        "/frontline/device/token",
        &[("cookie", &format!("oxy_kiosk={cookie}"))],
        body,
    )
    .await
}

/// A signed mint that must succeed; the token.
async fn mint(device: Uuid, cookie: &str, key: &TillKey) -> String {
    let (status, body) = mint_call(cookie, Some(key.proof(device))).await;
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

/// A refused mint: its status and `code`.
async fn refusal(cookie: &str, body: Option<Value>) -> (StatusCode, String) {
    let (status, body) = mint_call(cookie, body).await;
    assert!(body.get("token").is_none(), "{body}");
    (
        status,
        body["code"].as_str().unwrap_or_default().to_string(),
    )
}

/// `POST /api/frontline/devices/bind` as a form, the way the confirm page and
/// a native till both send it; the status and the `oxy_kiosk` value it set.
async fn bind_form(body: String) -> (StatusCode, Option<String>) {
    let req = Request::builder()
        .method("POST")
        .uri("/frontline/devices/bind")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body))
        .unwrap();
    let resp = flat_api().oneshot(req).await.expect("oneshot");
    let cookie = resp
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|v| v.strip_prefix("oxy_kiosk="))
        .map(|v| v.split(';').next().unwrap_or_default().to_string());
    (resp.status(), cookie)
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

/// The token is minted from the device's cookie and its key together: with a
/// correctly signed body, no cookie, a person's session, a device token, a
/// forged cookie or a revoked device's answer the one opaque 401.
#[tokio::test]
async fn only_a_bound_devices_cookie_mints_a_token() {
    let f = fixture().await;
    let (device, cookie, key) = bound_device(&f.db, f.org_id, "Front till").await;
    let token = mint(device, &cookie, &key).await;
    assert!(token.starts_with("oxy_dvc_"));

    let signed = key.proof(device);
    let refused = |headers: Vec<(&'static str, String)>| {
        let body = signed.clone();
        async move {
            let headers: Vec<(&str, &str)> =
                headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let (status, body) = call(
                flat_api(),
                "POST",
                "/frontline/device/token",
                &headers,
                Some(body),
            )
            .await;
            assert_eq!(body["error"], "not an enrolled device", "{body}");
            status
        }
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

/// The cookie alone no longer mints, and neither does the cookie with a
/// request signed by any key but the one the device enrolled.
#[tokio::test]
async fn the_cookie_alone_or_another_key_mints_nothing() {
    let f = fixture().await;
    let (device, cookie, key) = bound_device(&f.db, f.org_id, "Front till").await;

    assert_eq!(
        refusal(&cookie, None).await,
        (StatusCode::UNAUTHORIZED, "device_proof_required".into()),
        "the cookie alone"
    );
    assert_eq!(
        refusal(&cookie, Some(json!({}))).await,
        (StatusCode::UNAUTHORIZED, "device_proof_required".into())
    );
    assert_eq!(
        refusal(&cookie, Some(TillKey::new().proof(device))).await,
        (StatusCode::UNAUTHORIZED, "bad_signature".into()),
        "another key"
    );
    // The right key over another device's id is not this device's proof.
    assert_eq!(
        refusal(&cookie, Some(key.proof(Uuid::new_v4()))).await,
        (StatusCode::UNAUTHORIZED, "bad_signature".into())
    );
    // A signature lifted onto another nonce or time fails too.
    let mut edited = key.proof(device);
    edited["nonce"] = json!(nonce());
    assert_eq!(
        refusal(&cookie, Some(edited)).await,
        (StatusCode::UNAUTHORIZED, "bad_signature".into())
    );
    mint(device, &cookie, &key).await;
}

/// A request is single-use and short-lived: the same body twice, the same
/// nonce under a new signature, and a timestamp more than five minutes off
/// either way are refused. A stale refusal tells the till the server's time.
#[tokio::test]
async fn a_replayed_or_stale_request_mints_nothing() {
    let f = fixture().await;
    let (device, cookie, key) = bound_device(&f.db, f.org_id, "Front till").await;

    let body = key.proof(device);
    let (status, _) = mint_call(&cookie, Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        refusal(&cookie, Some(body.clone())).await,
        (StatusCode::UNAUTHORIZED, "replayed_nonce".into()),
        "the same request again"
    );
    let now = chrono::Utc::now().timestamp();
    let used = body["nonce"].as_str().unwrap().to_string();
    assert_eq!(
        refusal(&cookie, Some(key.proof_at(device, now, &used))).await,
        (StatusCode::UNAUTHORIZED, "replayed_nonce".into()),
        "the same nonce, signed again"
    );

    // Well past the 300 s edge (which the unit tests pin), so a second ticking
    // between requests cannot make the future one fresh.
    for ts in [now - 360, now + 360] {
        let (status, body) = mint_call(&cookie, Some(key.proof_at(device, ts, &nonce()))).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(body["code"], "stale_timestamp");
        let server_time = body["server_time"].as_i64().expect("server_time");
        assert!((server_time - now).abs() < 60, "{server_time} vs {now}");
    }
    // Inside the window either way is fine.
    for ts in [now - 240, now + 240] {
        let (status, body) = mint_call(&cookie, Some(key.proof_at(device, ts, &nonce()))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
}

/// A device bound without a key — before keys existed, or by a browser — gets
/// no token, and is told to re-enrol. Re-enrolled with a key, it mints.
#[tokio::test]
async fn a_device_without_a_key_is_told_to_re_enrol() {
    let f = fixture().await;
    let (device, cookie) = bound_with(&f.db, f.org_id, "Old till", None).await;
    let key = TillKey::new();
    let (status, body) = mint_call(&cookie, Some(key.proof(device))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "device_key_required");
    assert!(
        body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("re-enrol"),
        "{body}"
    );
    assert!(body.get("token").is_none());

    let (_, link) = reenrol_link(&f.db, f.org_id, device).await.expect("link");
    let (_, new_cookie) = bind_with_token_and_key(&f.db, &link, Some(&key.public()))
        .await
        .expect("re-enrol with a key");
    mint(device, &new_cookie, &key).await;
}

/// The ambient cookie. A browser kiosk is bound through the confirm page's
/// form, which sends no key, so its cookie — the one every page in that
/// browser carries, another custom app's included — mints nothing, signed or
/// not. A page cannot reach a native till's Keystore key either, so even a
/// keyed device's cookie, sent on its own, mints nothing.
#[tokio::test]
async fn a_page_in_an_enrolled_browser_cannot_mint() {
    let f = fixture().await;
    let (row, link) = create(
        &f.db,
        f.org_id,
        NewDevice {
            name: "Counter browser",
            ..Default::default()
        },
    )
    .await
    .expect("create");
    let (status, cookie) = bind_form(format!("token={link}")).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let cookie = cookie.expect("the confirm page sets the kiosk cookie");

    // What another app's page can send: the cookie, with or without a body
    // signed by a key of its own making.
    for body in [None, Some(TillKey::new().proof(row.id))] {
        assert_eq!(
            refusal(&cookie, body).await,
            (StatusCode::FORBIDDEN, "device_key_required".into())
        );
    }
    // A keyed till's cookie alone, as a page holding it would send it.
    let (_, till_cookie, _key) = bound_device(&f.db, f.org_id, "Front till").await;
    assert_eq!(
        refusal(&till_cookie, None).await,
        (StatusCode::UNAUTHORIZED, "device_proof_required".into())
    );
}

/// A native till binds through the same form with its public key: a bad key
/// is refused before the link is spent, a good one binds and mints.
#[tokio::test]
async fn a_native_bind_with_a_public_key_mints() {
    let f = fixture().await;
    let (row, link) = create(
        &f.db,
        f.org_id,
        NewDevice {
            name: "Front till",
            ..Default::default()
        },
    )
    .await
    .expect("create");
    let (status, cookie) = bind_form(format!("token={link}&public_key=not-a-key")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(cookie.is_none());

    let key = TillKey::new();
    let (status, cookie) = bind_form(format!("token={link}&public_key={}", key.public_b64())).await;
    assert_eq!(
        status,
        StatusCode::SEE_OTHER,
        "the link survived the bad key"
    );
    let cookie = cookie.expect("kiosk cookie");
    mint(row.id, &cookie, &key).await;
}

/// Every route but the function route reads the device token as an unknown
/// bearer: org admin, frontline worker and device management, the roster and
/// the PIN login, the org list. Not refused one by one — none of them can
/// read it.
#[tokio::test]
async fn a_device_token_reaches_no_org_admin_frontline_or_person_route() {
    let f = fixture().await;
    let (device, cookie, key) = bound_device(&f.db, f.org_id, "Front till").await;
    let token = mint(device, &cookie, &key).await;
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
    let (device, cookie, key) = bound_device(&f.db, f.org_id, "Front till").await;
    set_device_apps(&f.db, f.org_id, device, &[granted.id], None)
        .await
        .expect("grant");
    let token = mint(device, &cookie, &key).await;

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
    let (foreign, foreign_cookie, foreign_key) = bound_device(&f.db, other_org, "Their till").await;
    set_device_apps(&f.db, other_org, foreign, &[theirs.id], None)
        .await
        .expect("grant theirs");
    let foreign_token = mint(foreign, &foreign_cookie, &foreign_key).await;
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
    let (device, cookie, key) = bound_device(&f.db, f.org_id, "Front till").await;
    set_device_apps(&f.db, f.org_id, device, &[app.id], None)
        .await
        .expect("grant");
    let token = mint(device, &cookie, &key).await;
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
    let (device, cookie, key) = bound_device(&f.db, f.org_id, "Drive-thru").await;
    set_device_apps(&f.db, f.org_id, device, &[app.id], None)
        .await
        .expect("grant");
    let token = mint(device, &cookie, &key).await;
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
/// tablet binding it with a new key), not a hand-written secret: until the
/// link is bound the old install's token keeps working; once it is, that
/// token, the old cookie and the old key are all dead, and the new install's
/// cookie and key mint a working token.
#[tokio::test]
async fn a_re_enrol_bind_kills_the_old_install_token() {
    let f = fixture().await;
    let slug = org_slug(&f.db, f.org_id).await;
    let app = published_app(&f.db, f.org_id, f.workspace_id).await;
    let (device, old_cookie, old_key) = bound_device(&f.db, f.org_id, "Front till").await;
    set_device_apps(&f.db, f.org_id, device, &[app.id], None)
        .await
        .expect("grant");
    let old_token = mint(device, &old_cookie, &old_key).await;

    let (_, link) = reenrol_link(&f.db, f.org_id, device)
        .await
        .expect("re-enrol link");
    assert_ne!(
        fn_call(&slug, &app.slug, &old_token, &[]).await,
        StatusCode::UNAUTHORIZED,
        "an unused re-enrol link changes nothing on the counter"
    );

    let new_key = TillKey::new();
    let (rebound, new_cookie) = bind_with_token_and_key(&f.db, &link, Some(&new_key.public()))
        .await
        .expect("bind the re-enrol link");
    assert_eq!(rebound.id, device, "the same device row carries on");
    assert_eq!(
        rebound.key_id,
        Some(new_key.public().key_id),
        "the key rotated"
    );
    assert_eq!(
        fn_call(&slug, &app.slug, &old_token, &[]).await,
        StatusCode::UNAUTHORIZED,
        "the old install's token after the re-enrol bind"
    );
    let (status, body) = mint_call(&old_cookie, Some(old_key.proof(device))).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (StatusCode::UNAUTHORIZED, Some("not an enrolled device")),
        "the old install's cookie and key mint nothing"
    );
    assert_eq!(
        refusal(&new_cookie, Some(old_key.proof(device))).await,
        (StatusCode::UNAUTHORIZED, "bad_signature".into()),
        "the old key, even beside the new cookie"
    );

    let new_token = mint(device, &new_cookie, &new_key).await;
    assert_ne!(
        fn_call(&slug, &app.slug, &new_token, &[]).await,
        StatusCode::UNAUTHORIZED,
        "the new install's token"
    );
}
