//! A device's own token and its app grants, against a real database.
//!
//! The token is minted from the kiosk cookie of a bound, unrevoked device
//! **and** a request signed by the key that device enrolled at bind, and from
//! nothing else; it resolves (`oxy_authn::frontline_device_token::
//! authenticate`) only while the row it names is bound, unrevoked and holds
//! the secret it was minted from: a revoke or a re-enrol kills it on the next
//! read. The grants are an org admin's, per device, of the org's own apps.
//!
//! Device keys are generated per test and never written down.

use aws_lc_rs::encoding::AsDer;
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};
use axum::http::{HeaderMap, HeaderValue, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use entity::{apps, org_kiosk_devices, organizations};
use oxy_api_frontline::frontline_device_proof::ProofRefusal;
use oxy_api_frontline::frontline_device_sync::{
    DeviceAppsError, MintOutcome, device_apps, mint_with_proof, set_device_apps,
};
use oxy_api_frontline::frontline_devices::{
    KIOSK_COOKIE_NAME, NewDevice, bind_with_token_and_key, create, reenrol_link, revoke,
};
use oxy_authn::frontline_device_key::{DevicePublicKey, signing_input};
use oxy_authn::frontline_device_token::{Minted, authenticate, parse};
use sea_orm::{ActiveModelTrait, ActiveValue, DatabaseConnection, EntityTrait};
use uuid::Uuid;

use crate::common::{Schema, fresh_db};

/// A till's key pair, made for one test.
struct TillKey(EcdsaKeyPair);

impl TillKey {
    fn new() -> Self {
        Self(EcdsaKeyPair::generate(&ECDSA_P256_SHA256_ASN1_SIGNING).expect("generate"))
    }

    /// The public half, as the bind form carries it.
    fn public(&self) -> DevicePublicKey {
        let der = self.0.public_key().as_der().expect("spki");
        DevicePublicKey::parse(&URL_SAFE_NO_PAD.encode(der.as_ref())).expect("a P-256 key")
    }

    /// The mint body `{ts, nonce, sig}` for `device` at `ts`.
    fn proof(&self, device: Uuid, ts: i64, nonce: &str) -> String {
        let sig = self
            .0
            .sign(&SystemRandom::new(), &signing_input(device, ts, nonce))
            .expect("sign");
        serde_json::json!({ "ts": ts, "nonce": nonce, "sig": URL_SAFE_NO_PAD.encode(sig.as_ref()) })
            .to_string()
    }
}

fn nonce() -> String {
    Uuid::new_v4().simple().to_string()
}

const KEY: [u8; 32] = [3; 32];

async fn seed_org(db: &DatabaseConnection) -> Uuid {
    let id = Uuid::new_v4();
    organizations::ActiveModel {
        id: ActiveValue::Set(id),
        name: ActiveValue::Set("Poke".into()),
        slug: ActiveValue::Set(format!("poke-{}", &id.simple().to_string()[..8])),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org");
    id
}

/// The org's one workspace (an org has one: `uq_workspaces_org_id`), made on
/// first use.
async fn workspace_of(db: &DatabaseConnection, org: Uuid) -> Uuid {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    if let Some(ws) = entity::workspaces::Entity::find()
        .filter(entity::workspaces::Column::OrgId.eq(org))
        .one(db)
        .await
        .expect("query workspace")
    {
        return ws.id;
    }
    let ws = Uuid::new_v4();
    entity::workspaces::ActiveModel {
        id: ActiveValue::Set(ws),
        org_id: ActiveValue::Set(Some(org)),
        name: ActiveValue::Set("workspace".into()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed workspace");
    ws
}

async fn seed_app(db: &DatabaseConnection, org: Uuid, name: &str) -> Uuid {
    let ws = workspace_of(db, org).await;
    let id = Uuid::new_v4();
    apps::ActiveModel {
        id: ActiveValue::Set(id),
        org_id: ActiveValue::Set(org),
        project_id: ActiveValue::Set(ws),
        slug: ActiveValue::Set(format!("{name}-{}", &id.simple().to_string()[..6])),
        name: ActiveValue::Set(name.into()),
        branch: ActiveValue::Set("main".into()),
        source_repo: ActiveValue::Set("git@example.com:poke/app.git".into()),
        status: ActiveValue::Set("active".into()),
        source_type: ActiveValue::Set("s3".into()),
        source_config: ActiveValue::Set(serde_json::json!({})),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed app");
    id
}

/// A device of `org`, bound with `key` (or none); its id and kiosk-cookie headers.
async fn bound_with(
    db: &DatabaseConnection,
    org: Uuid,
    key: Option<&TillKey>,
) -> (Uuid, HeaderMap) {
    let (row, link) = create(
        db,
        org,
        NewDevice {
            name: "Front till",
            ..Default::default()
        },
    )
    .await
    .expect("create");
    let public = key.map(TillKey::public);
    let (_, cookie) = bind_with_token_and_key(db, &link, public.as_ref())
        .await
        .expect("bind");
    (row.id, cookie_headers(&cookie))
}

async fn bound(db: &DatabaseConnection, org: Uuid) -> (Uuid, HeaderMap) {
    bound_with(db, org, None).await
}

fn cookie_headers(cookie: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(
        header::COOKIE,
        HeaderValue::from_str(&format!("{KIOSK_COOKIE_NAME}={cookie}")).unwrap(),
    );
    h
}

async fn mint(
    db: &DatabaseConnection,
    cookie: &HeaderMap,
    body: &str,
    now: DateTime<Utc>,
) -> MintOutcome {
    mint_with_proof(db, cookie, body, &KEY, now)
        .await
        .expect("lookup")
}

/// A signed mint for `device` that must succeed; the row and the token.
async fn minted(
    db: &DatabaseConnection,
    cookie: &HeaderMap,
    key: &TillKey,
    device: Uuid,
) -> (org_kiosk_devices::Model, Minted) {
    let now = Utc::now();
    match mint(
        db,
        cookie,
        &key.proof(device, now.timestamp(), &nonce()),
        now,
    )
    .await
    {
        MintOutcome::Minted(row, minted) => (*row, minted),
        other => panic!("expected a token, got {other:?}"),
    }
}

fn refused(outcome: MintOutcome) -> Option<ProofRefusal> {
    match outcome {
        MintOutcome::Refused(r) => Some(r),
        _ => None,
    }
}

async fn resolves(db: &DatabaseConnection, token: &str) -> bool {
    let presented = parse(token).expect("a device token");
    authenticate(db, &presented, &KEY, Utc::now())
        .await
        .expect("lookup")
        .is_some()
}

#[tokio::test]
async fn a_token_lives_with_its_devices_secret_and_dies_with_a_revoke_or_a_re_enrol() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let org = seed_org(&db).await;
    let key = TillKey::new();

    let (device, cookie) = bound_with(&db, org, Some(&key)).await;
    let (row, token) = minted(&db, &cookie, &key, device).await;
    assert_eq!(row.id, device);
    assert!(resolves(&db, &token.token).await);

    // No cookie, or a forged one: nothing is minted, signed or not.
    let now = Utc::now();
    assert!(matches!(
        mint(
            &db,
            &HeaderMap::new(),
            &key.proof(device, now.timestamp(), &nonce()),
            now
        )
        .await,
        MintOutcome::NotADevice
    ));

    // Re-enrol: a new secret on the row. The old token stops at once.
    org_kiosk_devices::ActiveModel {
        id: ActiveValue::Set(device),
        secret_hash: ActiveValue::Set(Some("f".repeat(64))),
        ..Default::default()
    }
    .update(&db)
    .await
    .expect("rotate");
    assert!(!resolves(&db, &token.token).await, "re-enrolled");
    // And the old cookie mints nothing any more, even signed by the key.
    let now = Utc::now();
    assert!(matches!(
        mint(
            &db,
            &cookie,
            &key.proof(device, now.timestamp(), &nonce()),
            now
        )
        .await,
        MintOutcome::NotADevice
    ));

    // Revoke.
    let (device, cookie) = bound_with(&db, org, Some(&key)).await;
    let (_, token) = minted(&db, &cookie, &key, device).await;
    assert!(resolves(&db, &token.token).await);
    assert!(revoke(&db, org, device).await.expect("revoke"));
    assert!(!resolves(&db, &token.token).await, "revoked");
}

/// The bind writes the key whole (id, alg, time) beside the new secret; a
/// re-enrol with another key replaces it, and one without a key clears it.
#[tokio::test]
async fn a_bind_writes_the_key_and_a_re_enrol_replaces_or_clears_it() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let org = seed_org(&db).await;
    let first = TillKey::new();
    let (device, _) = bound_with(&db, org, Some(&first)).await;
    let row = org_kiosk_devices::Entity::find_by_id(device)
        .one(&db)
        .await
        .expect("read")
        .expect("row");
    assert_eq!(row.public_key, Some(first.public().spki_b64));
    assert_eq!(row.key_id, Some(first.public().key_id));
    assert_eq!(row.key_alg.as_deref(), Some("ES256"));
    assert!(row.key_bound_at.is_some());

    let second = TillKey::new();
    let (_, link) = reenrol_link(&db, org, device).await.expect("link");
    bind_with_token_and_key(&db, &link, Some(&second.public()))
        .await
        .expect("re-enrol with a new key");
    let row = org_kiosk_devices::Entity::find_by_id(device)
        .one(&db)
        .await
        .expect("read")
        .expect("row");
    assert_eq!(row.public_key, Some(second.public().spki_b64));
    assert_eq!(row.key_id, Some(second.public().key_id));
    assert_eq!(row.key_alg.as_deref(), Some("ES256"));
    assert!(row.key_bound_at.is_some());

    let (_, link) = reenrol_link(&db, org, device).await.expect("link");
    let (row, cookie) = bind_with_token_and_key(&db, &link, None)
        .await
        .expect("re-enrol without a key");
    assert_eq!(
        (row.public_key, row.key_id, row.key_alg, row.key_bound_at),
        (None, None, None, None)
    );
    let now = Utc::now();
    assert_eq!(
        refused(
            mint(
                &db,
                &cookie_headers(&cookie),
                &second.proof(device, now.timestamp(), &nonce()),
                now
            )
            .await
        ),
        Some(ProofRefusal::NoKey),
        "the cleared key no longer mints"
    );
}

/// Each refusal past the cookie, decided against the database: a device with
/// no key, a missing proof, a stale time, another key, and a nonce already
/// spent. Two mints racing on one nonce get exactly one token.
#[tokio::test]
async fn a_mint_needs_a_fresh_signed_unused_proof_by_the_enrolled_key() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let org = seed_org(&db).await;
    let key = TillKey::new();

    let (keyless, keyless_cookie) = bound(&db, org).await;
    let now = Utc::now();
    assert_eq!(
        refused(
            mint(
                &db,
                &keyless_cookie,
                &key.proof(keyless, now.timestamp(), &nonce()),
                now
            )
            .await
        ),
        Some(ProofRefusal::NoKey)
    );

    let (device, cookie) = bound_with(&db, org, Some(&key)).await;
    let now = Utc::now();
    let ts = now.timestamp();
    assert_eq!(
        refused(mint(&db, &cookie, "", now).await),
        Some(ProofRefusal::Missing)
    );
    assert_eq!(
        refused(mint(&db, &cookie, &key.proof(device, ts, "short"), now).await),
        Some(ProofRefusal::Missing)
    );
    assert_eq!(
        refused(mint(&db, &cookie, &key.proof(device, ts - 301, &nonce()), now).await),
        Some(ProofRefusal::Stale)
    );
    assert_eq!(
        refused(
            mint(
                &db,
                &cookie,
                &TillKey::new().proof(device, ts, &nonce()),
                now
            )
            .await
        ),
        Some(ProofRefusal::BadSignature)
    );

    let once = nonce();
    let body = key.proof(device, ts, &once);
    let (a, b) = tokio::join!(
        mint(&db, &cookie, &body, now),
        mint(&db, &cookie, &body, now)
    );
    let tokens = [&a, &b]
        .iter()
        .filter(|o| matches!(o, MintOutcome::Minted(..)))
        .count();
    assert_eq!(tokens, 1, "one nonce, one token: {a:?} / {b:?}");
    assert_eq!(
        refused(mint(&db, &cookie, &key.proof(device, ts, &once), now).await),
        Some(ProofRefusal::Replayed),
        "the same nonce under a fresh signature"
    );
}

#[tokio::test]
async fn an_org_admin_grants_a_device_its_own_orgs_apps_and_nothing_else() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let org = seed_org(&db).await;
    let other = seed_org(&db).await;
    let till = seed_app(&db, org, "Till").await;
    let board = seed_app(&db, org, "Board").await;
    let theirs = seed_app(&db, other, "Theirs").await;
    let (device, _) = bound(&db, org).await;

    // Another org's app: refused, and nothing written.
    assert!(matches!(
        set_device_apps(&db, org, device, &[till, theirs], None).await,
        Err(DeviceAppsError::BadApp)
    ));
    assert!(
        device_apps(&db, org, device)
            .await
            .expect("list")
            .is_empty()
    );

    // Another org's admin cannot touch this device.
    assert!(matches!(
        set_device_apps(&db, other, device, &[theirs], None).await,
        Err(DeviceAppsError::NotFound)
    ));
    assert!(matches!(
        device_apps(&db, other, device).await,
        Err(DeviceAppsError::NotFound)
    ));

    // Replace, whole: before and after are answered for the audit.
    let (before, after) = set_device_apps(&db, org, device, &[till, board], None)
        .await
        .expect("grant");
    assert!(before.is_empty());
    assert_eq!(after.len(), 2);
    let (before, after) = set_device_apps(&db, org, device, &[till], None)
        .await
        .expect("narrow");
    assert_eq!(before.len(), 2);
    assert_eq!(after, vec![till]);
    let listed = device_apps(&db, org, device).await.expect("list");
    assert_eq!(listed.iter().map(|a| a.id).collect::<Vec<_>>(), vec![till]);

    // A revoked device takes no grants.
    assert!(revoke(&db, org, device).await.expect("revoke"));
    assert!(matches!(
        set_device_apps(&db, org, device, &[till], None).await,
        Err(DeviceAppsError::Revoked)
    ));
}
