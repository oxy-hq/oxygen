//! A device's key at bind, and the proof of possession its device token is
//! minted for. The protocol and its reasons are
//! `oxy_authn::frontline_device_key`'s module doc; this is the database side.
//!
//! - **Bind.** The bind form may carry `public_key`. It is parsed *before* the
//!   enrol link is spent, so a bad key costs the tablet nothing, and written in
//!   the same UPDATE that sets the new secret ([`bind_update`]). A bind without
//!   one clears any key the row had, so a re-enrol from a client without a key
//!   leaves a device that gets no token rather than one still trusting the old
//!   install's key.
//! - **Mint.** [`check`] decides a mint request for a device the kiosk cookie
//!   already proved: the row must hold a whole key, the body must carry a fresh,
//!   signed, never-used nonce. The nonce is recorded only after the signature
//!   verifies, so only the key's holder can write rows.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Duration, Utc};
use entity::{org_kiosk_device_nonces as nonces, org_kiosk_devices as devices};
use oxy_authn::frontline_device_key::{
    self as key, ALG, DevicePublicKey, KeyError, NONCE_RETENTION_SECONDS,
};
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{ActiveValue::Set, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter};
use serde::Deserialize;
use uuid::Uuid;

/// The key the bind form carried, or `None` when it carried none (a browser's
/// confirm page never does).
pub fn key_from_form(public_key: Option<&str>) -> Result<Option<DevicePublicKey>, KeyError> {
    match public_key.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(text) => DevicePublicKey::parse(text).map(Some),
    }
}

/// The UPDATE that spends an enrol link on `row_id`: the new secret, bound and
/// seen now, the link cleared, and the device's key set to `key` — or cleared
/// when there is none. `link` is the live-link condition the bind read with,
/// so a revoke or a second bind in between makes it match nothing.
pub(crate) fn bind_update(
    row_id: Uuid,
    link: sea_orm::Condition,
    secret_hash: String,
    key: Option<&DevicePublicKey>,
    now: DateTime<Utc>,
) -> sea_orm::UpdateMany<devices::Entity> {
    devices::Entity::update_many()
        .col_expr(devices::Column::SecretHash, Expr::value(secret_hash))
        .col_expr(devices::Column::BoundAt, Expr::value(now))
        .col_expr(devices::Column::LastSeenAt, Expr::value(now))
        .col_expr(
            devices::Column::EnrolTokenHash,
            Expr::value(Option::<String>::None),
        )
        .col_expr(
            devices::Column::EnrolExpiresAt,
            Expr::value(Option::<DateTime<Utc>>::None),
        )
        .col_expr(
            devices::Column::PublicKey,
            Expr::value(key.map(|k| k.spki_b64.clone())),
        )
        .col_expr(
            devices::Column::KeyId,
            Expr::value(key.map(|k| k.key_id.clone())),
        )
        .col_expr(
            devices::Column::KeyAlg,
            Expr::value(key.map(|_| ALG.to_string())),
        )
        .col_expr(devices::Column::KeyBoundAt, Expr::value(key.map(|_| now)))
        .filter(devices::Column::Id.eq(row_id))
        .filter(link)
}

/// The body of `POST /api/frontline/device/token`.
#[derive(Debug, Deserialize)]
pub struct DeviceProof {
    /// Unix time in seconds, from the device's clock.
    pub ts: i64,
    /// Single-use, 16 to 128 base64url characters.
    pub nonce: String,
    /// base64url ECDSA P-256 / SHA-256 signature over
    /// `frontline_device_key::signing_input`.
    pub sig: String,
}

/// Why a device the cookie proved still gets no token. Told to that device
/// only — the cookie already said which device it is — so each reason is its
/// own answer, for the client to act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProofRefusal {
    /// The row holds no key: it was bound without one, or before keys existed.
    NoKey,
    /// No proof, or not one in the protocol's shape.
    Missing,
    /// The timestamp is more than `SKEW_SECONDS` from the server's.
    Stale,
    /// Not the enrolled key's signature over this request.
    BadSignature,
    /// This nonce was already used by this device.
    Replayed,
}

impl ProofRefusal {
    pub fn code(self) -> &'static str {
        match self {
            Self::NoKey => "device_key_required",
            Self::Missing => "device_proof_required",
            Self::Stale => "stale_timestamp",
            Self::BadSignature => "bad_signature",
            Self::Replayed => "replayed_nonce",
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::NoKey => {
                "this device has no enrolled key, so it gets no device token: re-enrol it \
                 (Settings \u{2192} Crew \u{2192} Re-enroll) from a client that sends a public key"
            }
            Self::Missing => "a device token needs a signed request: {ts, nonce, sig}",
            Self::Stale => "ts is too far from the server's time; see server_time",
            Self::BadSignature => "sig is not this device's enrolled key's signature",
            Self::Replayed => "this nonce was already used",
        }
    }

    /// The answer: `403` when the device must be re-enrolled, `401` for a
    /// request it can sign again. A stale one carries the server's time, so a
    /// client with a drifting clock can correct it and retry.
    pub fn response(self, now: DateTime<Utc>) -> Response {
        let status = match self {
            Self::NoKey => StatusCode::FORBIDDEN,
            _ => StatusCode::UNAUTHORIZED,
        };
        let mut body = serde_json::json!({ "error": self.message(), "code": self.code() });
        if self == Self::Stale {
            body["server_time"] = now.timestamp().into();
        }
        (status, Json(body)).into_response()
    }
}

/// The row's enrolled key (its SPKI), only when the row holds a whole one:
/// all four key columns set and the algorithm the one accepted. A row with a
/// partial key is read as having none, so it gets `NoKey` rather than a mint.
/// No CHECK holds the four together yet (the migration that added them says
/// why); [`bind_update`] writes them together and this reads them together.
fn enrolled_key(row: &devices::Model) -> Option<&str> {
    match (
        row.public_key.as_deref(),
        row.key_id.as_deref(),
        row.key_alg.as_deref(),
        row.key_bound_at,
    ) {
        (Some(spki), Some(_), Some(alg), Some(_)) if alg == ALG => Some(spki),
        _ => None,
    }
}

/// Decide a mint request's proof for `row`, a device its kiosk cookie already
/// resolved. `Ok(Ok(()))` mints; a database error is `Err`.
pub async fn check(
    db: &DatabaseConnection,
    row: &devices::Model,
    body: &str,
    now: DateTime<Utc>,
) -> Result<Result<(), ProofRefusal>, DbErr> {
    let Some(spki) = enrolled_key(row) else {
        return Ok(Err(ProofRefusal::NoKey));
    };
    let Ok(proof) = serde_json::from_str::<DeviceProof>(body) else {
        return Ok(Err(ProofRefusal::Missing));
    };
    if !key::valid_nonce(&proof.nonce) {
        return Ok(Err(ProofRefusal::Missing));
    }
    if !key::fresh(proof.ts, now.timestamp()) {
        return Ok(Err(ProofRefusal::Stale));
    }
    let signed = key::signing_input(row.id, proof.ts, &proof.nonce);
    if !key::verify(spki, &signed, &proof.sig) {
        return Ok(Err(ProofRefusal::BadSignature));
    }
    if !spend_nonce(db, row.id, &proof.nonce, now).await? {
        return Ok(Err(ProofRefusal::Replayed));
    }
    Ok(Ok(()))
}

/// Record `nonce` as used by `device`: `false` when it already was. One
/// INSERT … ON CONFLICT DO NOTHING, so two replicas racing on one nonce agree
/// on a single winner. First, the device's nonces too old to ever be accepted
/// again are dropped (`NONCE_RETENTION_SECONDS`), which keeps the table to a
/// few rows per device.
async fn spend_nonce(
    db: &DatabaseConnection,
    device: Uuid,
    nonce: &str,
    now: DateTime<Utc>,
) -> Result<bool, DbErr> {
    nonces::Entity::delete_many()
        .filter(nonces::Column::DeviceId.eq(device))
        .filter(nonces::Column::SeenAt.lt(now - Duration::seconds(NONCE_RETENTION_SECONDS)))
        .exec(db)
        .await?;
    let inserted = nonces::Entity::insert(nonces::ActiveModel {
        device_id: Set(device),
        nonce: Set(nonce.to_string()),
        seen_at: Set(now.into()),
    })
    .on_conflict(
        OnConflict::columns([nonces::Column::DeviceId, nonces::Column::Nonce])
            .do_nothing()
            .to_owned(),
    )
    .exec_without_returning(db)
    .await?;
    Ok(inserted == 1)
}

#[cfg(test)]
#[path = "frontline_device_proof_tests.rs"]
mod tests;
