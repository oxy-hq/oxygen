//! A device's own token and its app grants, against a real database.
//!
//! The token is minted from the kiosk cookie of a bound, unrevoked device and
//! from nothing else, and it resolves (`oxy_authn::frontline_device_token::
//! authenticate`) only while the row it names is bound, unrevoked and holds
//! the secret it was minted from: a revoke or a re-enrol kills it on the next
//! read. The grants are an org admin's, per device, of the org's own apps.

use axum::http::{HeaderMap, HeaderValue, header};
use chrono::Utc;
use entity::{apps, org_kiosk_devices, organizations};
use oxy_api_frontline::frontline_device_sync::{
    DeviceAppsError, device_apps, mint_for_cookie, set_device_apps,
};
use oxy_api_frontline::frontline_devices::{
    KIOSK_COOKIE_NAME, NewDevice, bind_with_token, create, revoke,
};
use oxy_authn::frontline_device_token::{authenticate, parse};
use sea_orm::{ActiveModelTrait, ActiveValue, DatabaseConnection};
use uuid::Uuid;

use crate::common::{Schema, fresh_db};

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

async fn bound(db: &DatabaseConnection, org: Uuid) -> (Uuid, HeaderMap) {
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
    let (_, cookie) = bind_with_token(db, &link).await.expect("bind");
    let mut h = HeaderMap::new();
    h.insert(
        header::COOKIE,
        HeaderValue::from_str(&format!("{KIOSK_COOKIE_NAME}={cookie}")).unwrap(),
    );
    (row.id, h)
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

    let (device, cookie) = bound(&db, org).await;
    let (row, minted) = mint_for_cookie(&db, &cookie, &KEY, Utc::now())
        .await
        .expect("lookup")
        .expect("a bound device mints");
    assert_eq!(row.id, device);
    assert!(resolves(&db, &minted.token).await);

    // No cookie, or a forged one: nothing is minted.
    assert!(
        mint_for_cookie(&db, &HeaderMap::new(), &KEY, Utc::now())
            .await
            .expect("lookup")
            .is_none()
    );

    // Re-enrol: a new secret on the row. The old token stops at once.
    org_kiosk_devices::ActiveModel {
        id: ActiveValue::Set(device),
        secret_hash: ActiveValue::Set(Some("f".repeat(64))),
        ..Default::default()
    }
    .update(&db)
    .await
    .expect("rotate");
    assert!(!resolves(&db, &minted.token).await, "re-enrolled");
    // And the old cookie mints nothing any more.
    assert!(
        mint_for_cookie(&db, &cookie, &KEY, Utc::now())
            .await
            .expect("lookup")
            .is_none()
    );

    // Revoke.
    let (device, cookie) = bound(&db, org).await;
    let (_, minted) = mint_for_cookie(&db, &cookie, &KEY, Utc::now())
        .await
        .expect("lookup")
        .expect("mints");
    assert!(resolves(&db, &minted.token).await);
    assert!(revoke(&db, org, device).await.expect("revoke"));
    assert!(!resolves(&db, &minted.token).await, "revoked");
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
