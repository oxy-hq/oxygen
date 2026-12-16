//! A bound device syncing on its own: the device token it mints with its
//! kiosk cookie and its enrolled key, and the apps an org admin lets it call
//! with that token.
//!
//! The threat reasoning — what a device token closes and what it does not —
//! is `oxy_authn::frontline_device_token`'s module doc. In short: a store till
//! trades its one-year `oxy_kiosk` cookie, plus a request signed by the key it
//! enrolled at bind, for a fifteen-minute token, keyed
//! from the device's current secret, that only the custom-app function route
//! reads, and only for a function that declared `"devices": true` in an app
//! an org admin granted **that device** here. A revoke or a re-enrol kills the
//! token on its next use; nothing else in Oxygen accepts it.
//!
//! - `POST /api/frontline/device/token` — public; the cookie says which device,
//!   and a signature by that device's enrolled key proves the request comes
//!   from it (`super::frontline_device_proof`). A device with no key gets no
//!   token. No PIN and no person: a device's token is the device's.
//! - `GET` / `PUT /api/orgs/{org_id}/frontline/devices/{id}/apps` — org admin,
//!   the same `FrontlineDeviceManage` ring as every kiosk route. The grants are
//!   their own table (`org_kiosk_device_apps`), never `app_members`: a device
//!   is not in any app's audience, and replacing an app's access list must not
//!   touch a till.

use std::collections::BTreeSet;

use axum::Json;
use axum::extract::Path;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use entity::{apps, org_kiosk_device_apps as grants, org_kiosk_devices as devices};
use oxy_authn::frontline_device_token::{self, Minted, TTL_SECONDS};
use oxy_platform::db::establish_connection;
use oxy_surface_core::audit;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    DatabaseTransaction, DbErr, EntityTrait, QueryFilter, QueryOrder, QuerySelect,
    TransactionTrait,
};
use serde::{Deserialize, Serialize};
use tracing::{instrument, warn};
use uuid::Uuid;

use super::frontline_device_proof::{self, ProofRefusal};
use super::frontline_devices::{ManagesFrontlineDevices, bound_device_row, json_error, no_store};
use oxy_access::role_guards::OrgAdminFor;

/// What a mint request comes to.
#[derive(Debug)]
pub enum MintOutcome {
    /// The kiosk cookie proves no device (absent, forged, revoked, stale —
    /// one answer, as for the roster).
    NotADevice,
    /// The cookie proved a device, and its proof of possession failed.
    Refused(ProofRefusal),
    /// A token for this device.
    Minted(Box<devices::Model>, Minted),
}

/// Mint a device token for the device this request's kiosk cookie proves,
/// when `body` carries that device's proof of possession: a request signed by
/// its enrolled key, fresh and never seen (`super::frontline_device_proof`).
/// The cookie alone mints nothing.
pub async fn mint_with_proof(
    db: &DatabaseConnection,
    headers: &HeaderMap,
    body: &str,
    master_key: &[u8; 32],
    now: chrono::DateTime<Utc>,
) -> Result<MintOutcome, DbErr> {
    let Some(row) = bound_device_row(db, headers).await? else {
        return Ok(MintOutcome::NotADevice);
    };
    let Some(secret_hash) = row.secret_hash.clone() else {
        return Ok(MintOutcome::NotADevice);
    };
    if let Err(refusal) = frontline_device_proof::check(db, &row, body, now).await? {
        return Ok(MintOutcome::Refused(refusal));
    }
    let minted = frontline_device_token::mint(master_key, row.id, &secret_hash, now);
    Ok(MintOutcome::Minted(Box::new(row), minted))
}

/// What `POST /api/frontline/device/token` answers.
#[derive(Serialize)]
pub struct DeviceTokenBody {
    /// Send as `Authorization: Bearer <token>` to
    /// `POST /customer-apps/{org}/{app}/fn/{name}`. Nothing else accepts it.
    pub token: String,
    pub token_type: &'static str,
    /// RFC 3339; renew before it.
    pub expires_at: String,
    /// Seconds from now, for a client whose clock it does not trust.
    pub expires_in: i64,
    pub device: DeviceTokenDevice,
}

#[derive(Serialize)]
pub struct DeviceTokenDevice {
    pub id: Uuid,
    pub org_id: Uuid,
    pub location_id: Option<Uuid>,
}

/// `POST /api/frontline/device/token` — public. Answers a fifteen-minute
/// device token to a request whose `oxy_kiosk` cookie resolves to a bound,
/// unrevoked device **and** whose JSON body `{ts, nonce, sig}` is signed by
/// that device's enrolled key. `401 not an enrolled device` to a request the
/// cookie proves nothing for, the same body whatever the reason; past the
/// cookie, the device is told why (`ProofRefusal`: `403` when it has no key and
/// must be re-enrolled, `401` otherwise). Never cached.
pub async fn device_token(headers: HeaderMap, body: String) -> Response {
    let mut resp = device_token_body(&headers, &body).await;
    no_store(&mut resp);
    resp
}

async fn device_token_body(headers: &HeaderMap, body: &str) -> Response {
    let unauthorized = || json_error(StatusCode::UNAUTHORIZED, "not an enrolled device");
    if super::frontline_kiosk_cookie::extract_kiosk_cookie(headers).is_none() {
        return unauthorized();
    }
    let Ok(db) = establish_connection().await else {
        return json_error(StatusCode::SERVICE_UNAVAILABLE, "database unavailable");
    };
    let now = Utc::now();
    let master_key = oxy_platform::secrets::get_encryption_key();
    match mint_with_proof(&db, headers, body, &master_key, now).await {
        Ok(MintOutcome::Minted(row, minted)) => Json(DeviceTokenBody {
            expires_in: (minted.expires_at - now)
                .num_seconds()
                .clamp(0, TTL_SECONDS),
            expires_at: minted.expires_at.to_rfc3339(),
            token: minted.token,
            token_type: "Bearer",
            device: DeviceTokenDevice {
                id: row.id,
                org_id: row.org_id,
                location_id: row.location_id,
            },
        })
        .into_response(),
        Ok(MintOutcome::Refused(refusal)) => refusal.response(now),
        Ok(MintOutcome::NotADevice) => unauthorized(),
        Err(e) => {
            warn!(error = %e, "device token: kiosk lookup failed");
            json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "could not check this device",
            )
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DeviceAppsError {
    #[error("no such device")]
    NotFound,
    #[error("a revoked device cannot be granted apps")]
    Revoked,
    #[error("every app must be one of this organization's")]
    BadApp,
    #[error("database error: {0}")]
    Db(#[from] DbErr),
}

/// One app a device may call, as the settings read it.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct DeviceApp {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
}

/// The apps `device_id` (of `org_id`) may call, by name. `NotFound` for
/// another org's device: the org filter is the fence, as for every kiosk route.
pub async fn device_apps(
    db: &DatabaseConnection,
    org_id: Uuid,
    device_id: Uuid,
) -> Result<Vec<DeviceApp>, DeviceAppsError> {
    devices::Entity::find_by_id(device_id)
        .filter(devices::Column::OrgId.eq(org_id))
        .one(db)
        .await?
        .ok_or(DeviceAppsError::NotFound)?;
    let ids = granted_app_ids(db, device_id).await?;
    Ok(apps::Entity::find()
        .filter(apps::Column::Id.is_in(ids))
        .filter(apps::Column::OrgId.eq(org_id))
        .order_by_asc(apps::Column::Name)
        .all(db)
        .await?
        .into_iter()
        .map(|a| DeviceApp {
            id: a.id,
            slug: a.slug,
            name: a.name,
        })
        .collect())
}

/// Replace the apps `device_id` may call with `app_ids`. Answers the grant
/// set as it was and as it is, sorted, so the caller can audit the change.
///
/// Every app must be this org's — checked before anything is written, so a
/// list with one foreign id changes nothing. A revoked device is refused: its
/// token is dead, and a grant on it could only ever mislead. One transaction
/// under the device row's lock, so two admins' replacements serialise.
pub async fn set_device_apps(
    db: &DatabaseConnection,
    org_id: Uuid,
    device_id: Uuid,
    app_ids: &[Uuid],
    granted_by: Option<Uuid>,
) -> Result<(Vec<Uuid>, Vec<Uuid>), DeviceAppsError> {
    let wanted: BTreeSet<Uuid> = app_ids.iter().copied().collect();
    let txn = db.begin().await?;
    lock_live_device(&txn, org_id, device_id).await?;
    all_org_apps(&txn, org_id, &wanted).await?;
    let before = granted_app_ids(&txn, device_id).await?;
    replace_grants(&txn, device_id, &before, &wanted, granted_by).await?;
    txn.commit().await?;
    Ok((before.into_iter().collect(), wanted.into_iter().collect()))
}

/// The apps `device_id` is granted, by id.
async fn granted_app_ids(
    db: &impl ConnectionTrait,
    device_id: Uuid,
) -> Result<BTreeSet<Uuid>, DbErr> {
    Ok(grants::Entity::find()
        .filter(grants::Column::DeviceId.eq(device_id))
        .all(db)
        .await?
        .into_iter()
        .map(|g| g.app_id)
        .collect())
}

/// Lock this org's device row for the rest of `txn`: `NotFound` for another
/// org's (or no) device, `Revoked` for a revoked one.
async fn lock_live_device(
    txn: &DatabaseTransaction,
    org_id: Uuid,
    device_id: Uuid,
) -> Result<(), DeviceAppsError> {
    let device = devices::Entity::find_by_id(device_id)
        .filter(devices::Column::OrgId.eq(org_id))
        .lock_exclusive()
        .one(txn)
        .await?
        .ok_or(DeviceAppsError::NotFound)?;
    if device.revoked_at.is_some() {
        return Err(DeviceAppsError::Revoked);
    }
    Ok(())
}

/// `BadApp` unless every id in `wanted` is an app of this org.
async fn all_org_apps(
    txn: &DatabaseTransaction,
    org_id: Uuid,
    wanted: &BTreeSet<Uuid>,
) -> Result<(), DeviceAppsError> {
    let known = apps::Entity::find()
        .filter(apps::Column::Id.is_in(wanted.iter().copied()))
        .filter(apps::Column::OrgId.eq(org_id))
        .all(txn)
        .await?
        .len();
    if known != wanted.len() {
        return Err(DeviceAppsError::BadApp);
    }
    Ok(())
}

/// Make the device's grants exactly `wanted`, given they are `before` now:
/// delete the rest, insert the new ones.
async fn replace_grants(
    txn: &DatabaseTransaction,
    device_id: Uuid,
    before: &BTreeSet<Uuid>,
    wanted: &BTreeSet<Uuid>,
    granted_by: Option<Uuid>,
) -> Result<(), DbErr> {
    grants::Entity::delete_many()
        .filter(grants::Column::DeviceId.eq(device_id))
        .filter(grants::Column::AppId.is_not_in(wanted.iter().copied()))
        .exec(txn)
        .await?;
    let now = Utc::now();
    for app_id in wanted.difference(before) {
        grants::ActiveModel {
            id: Set(Uuid::new_v4()),
            device_id: Set(device_id),
            app_id: Set(*app_id),
            granted_by: Set(granted_by),
            created_at: Set(now.into()),
        }
        .insert(txn)
        .await?;
    }
    Ok(())
}

/// `GET /api/orgs/{org_id}/frontline/devices/{id}/apps` — org admin.
/// `{ "apps": [{ id, slug, name }] }`, by name.
#[instrument(skip_all, fields(org = %org_id, device = %id))]
pub async fn list_device_apps(
    OrgAdminFor(_ctx, _): ManagesFrontlineDevices,
    Path((org_id, id)): Path<(Uuid, Uuid)>,
) -> Response {
    let Ok(db) = establish_connection().await else {
        return json_error(StatusCode::SERVICE_UNAVAILABLE, "database unavailable");
    };
    match device_apps(&db, org_id, id).await {
        Ok(apps) => Json(serde_json::json!({ "apps": apps })).into_response(),
        Err(DeviceAppsError::NotFound) => json_error(StatusCode::NOT_FOUND, "no such device"),
        Err(e) => {
            warn!(error = %e, "device apps list failed");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "list failed")
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct SetDeviceAppsRequest {
    pub apps: Vec<Uuid>,
}

/// `PUT /api/orgs/{org_id}/frontline/devices/{id}/apps` — org admin. Replaces
/// the apps the device may call with its device token, and answers the new
/// list as `GET` does. `400` for an app that is not this org's, `404` for
/// another org's device, `409` for a revoked one. Audited as
/// `frontline.device.apps_set` when the set changed.
#[instrument(skip_all, fields(org = %org_id, device = %id))]
pub async fn put_device_apps(
    OrgAdminFor(_ctx, _): ManagesFrontlineDevices,
    actor: oxy_surface_core::audit::RequestActor,
    Path((org_id, id)): Path<(Uuid, Uuid)>,
    Json(req): Json<SetDeviceAppsRequest>,
) -> Response {
    let Ok(db) = establish_connection().await else {
        return json_error(StatusCode::SERVICE_UNAVAILABLE, "database unavailable");
    };
    match set_device_apps(&db, org_id, id, &req.apps, Some(actor.id)).await {
        Ok((before, after)) => {
            if before != after {
                audit::record_best_effort(
                    &db,
                    audit::AuditEntry::for_request(&actor, "frontline.device.apps_set")
                        .org(org_id)
                        .target("frontline_device", id.to_string(), String::new())
                        .change(
                            serde_json::json!({ "apps": before }),
                            serde_json::json!({ "apps": after }),
                        ),
                )
                .await;
            }
            match device_apps(&db, org_id, id).await {
                Ok(apps) => Json(serde_json::json!({ "apps": apps })).into_response(),
                Err(e) => {
                    warn!(error = %e, "device apps read-back failed");
                    json_error(StatusCode::INTERNAL_SERVER_ERROR, "read-back failed")
                }
            }
        }
        Err(DeviceAppsError::NotFound) => json_error(StatusCode::NOT_FOUND, "no such device"),
        Err(e @ DeviceAppsError::Revoked) => json_error(StatusCode::CONFLICT, e.to_string()),
        Err(e @ DeviceAppsError::BadApp) => json_error(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => {
            warn!(error = %e, "device apps set failed");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "set failed")
        }
    }
}
