//! The frontline device token: a bound store device's own short-lived
//! credential, for calling its custom app's functions with nobody signed in.
//!
//! # The threat, and the shape of the answer
//!
//! A store till sends its sales from a local outbox to its app's functions.
//! Until this, every call carried the signed-in person's 12-hour token: with
//! nobody signed in, or once a token ran out, sales waited, and a card sale
//! asked for a PIN again mid-payment. The till needs a credential of its own —
//! and the obvious ones are each too wide. The kiosk cookie (`oxy_kiosk`) is a
//! one-year secret; sending it to every function call would make it a bearer
//! credential on the busiest route. A service account is an org member and
//! reaches every org route its role allows. Running as the app's owner is the
//! owner's authority.
//!
//! So the device trades its cookie for a token that is **short** (fifteen
//! minutes, [`TTL_SECONDS`]), **narrow** (accepted on one route shape only)
//! and **dead the moment its device is**:
//!
//! - **Minted from the device, never a PIN.** `POST /api/frontline/device/token`
//!   answers only a request carrying an `oxy_kiosk` cookie that resolves to a
//!   bound, unrevoked device (`frontline_devices::bound_device`), the same
//!   proof the roster asks for, **and** signed by the key that device enrolled
//!   at bind, with a fresh, single-use nonce ([`super::frontline_device_key`]).
//!   A device with no key gets no token. No person's credential is involved or
//!   consulted.
//! - **Keyed from the device's current secret.** The MAC key is derived from
//!   the deployment's master key *and* the device row's `secret_hash`
//!   ([`mac_key`]). There is no token table: a token is valid while the row
//!   it names is bound, unrevoked and still holds the secret it was minted
//!   from, which is checked by reading the row on **every** call, uncached. A
//!   revoke kills every token of the device on the next call; a re-enrol
//!   (which writes a new `secret_hash`) kills them the same way, with no list
//!   to clear and no cache to wait out.
//! - **Accepted in one place.** Only the custom-app function route
//!   (`/customer-apps/{org}/{app}/fn/{name}`) parses it, before the ordinary
//!   authentication, and only for a production call. The request
//!   authenticator every other route uses does not know the prefix, so this
//!   token there is an unknown bearer: 401 on every authenticated route, as
//!   for any garbage, and on a public one (the roster, the PIN login) no
//!   credential at all — the roster answers it the empty list any caller
//!   without a kiosk cookie gets. It is not a
//!   session, an API token, a service account or a user, so no org route, no
//!   frontline worker or device route, no roster or PIN login, and no other
//!   app's data surface can be reached with it — not because each refuses it,
//!   but because none of them can read it.
//! - **Narrowed by the model.** At the function route the device is decided by
//!   `oxy_authz::kiosk_device`: one action (`KioskDeviceCall`) on an app of its
//!   own org that an org admin granted it (`org_kiosk_device_apps`), and the
//!   function must declare `"devices": true`. Every other action is refused by
//!   name, and no person, token or staff standing holds that action.
//! - **A device inside the function.** `ctx.user.kind` is `"device"`, with the
//!   device's id, location and org; no email, name, role or teams. The run may
//!   not call another app, publish an event, use an `oxygen` / `platform` host
//!   op, read the org's people, notify them or write a secret, and gets no
//!   workspace role.
//!
//! # What this does not close
//!
//! - **The tablet itself.** Whoever holds the bound device can *use* its key
//!   (a rooted till can sign anything), and so can mint tokens until the
//!   device is revoked — the same as the PIN pad it already is. Revoke is the
//!   answer to a lost or stolen till. What the key does close is a **copy**: a
//!   kiosk secret lifted from a backup or a storage dump mints nothing without
//!   the hardware-held key.
//! - **Not the ambient cookie, any more.** A browser kiosk carries the cookie
//!   on every request to the API's origin, so any page there — another custom
//!   app on the same origin included — can *send* a mint request. It cannot
//!   sign one: a browser kiosk is bound by the confirm page, which sends no
//!   key, so it has none and is refused (`device_key_required`). A WebCrypto
//!   key would not help, because same-origin script could use it; browser
//!   kiosks sync under the signed-in person's token instead
//!   (`internal-docs/proposals/edge-authorization.md`, §9).
//! - **The function's own choices.** An opted-in function decides what a
//!   device's request may write to the app's own data. `"devices": true` is
//!   the author saying the function treats its input the way a webhook must.
//! - **A token already handed out.** A copied token works until it expires or
//!   its device is revoked or re-enrolled — at most fifteen minutes otherwise.
//! - **A database reader.** Someone who can read the platform database *and*
//!   the master key can forge tokens; the database alone cannot, because the
//!   key mixes in the master key.

use chrono::{DateTime, Duration, Utc};
use hmac::{Hmac, KeyInit, Mac};
use http::HeaderMap;
use sha2::Sha256;
use uuid::Uuid;

/// The prefix that marks a device token on the wire. Deliberately outside
/// `token::format`'s `oxy_(pat|sat|ci|sbx)_` set: the request authenticator
/// must not recognise it.
pub const PREFIX: &str = "oxy_dvc_";

/// How long a token lives: fifteen minutes. Long enough that a till renews
/// once per quarter hour, short enough that a copied token is soon worthless
/// even when nobody revokes anything.
pub const TTL_SECONDS: i64 = 15 * 60;

/// The domain-separation label every key and MAC begins with.
const DOMAIN: &[u8] = b"oxy-frontline-device-token:v1\0";

/// A token as minted: the bearer value and when it stops working.
#[derive(Clone, PartialEq, Eq)]
pub struct Minted {
    pub token: String,
    pub expires_at: DateTime<Utc>,
}

impl std::fmt::Debug for Minted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the token.
        f.debug_struct("Minted")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// A token as presented, parsed but not yet checked against its device.
#[derive(Clone, PartialEq, Eq)]
pub struct Presented {
    pub device_id: Uuid,
    expires: i64,
    mac: [u8; 32],
}

impl std::fmt::Debug for Presented {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Presented")
            .field("device_id", &self.device_id)
            .finish_non_exhaustive()
    }
}

/// The MAC key for one device: the master key's HMAC over the device's
/// current `secret_hash`. A new secret is a new key, so rotating the secret
/// (re-enrol) is what kills the old tokens; the master key is what keeps a
/// database read alone from forging one.
fn mac_key(master_key: &[u8; 32], secret_hash: &str) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(master_key)
        .expect("HMAC takes a key of any length");
    mac.update(DOMAIN);
    mac.update(secret_hash.as_bytes());
    mac.finalize().into_bytes().into()
}

fn mac_of(key: &[u8; 32], device_id: Uuid, expires: i64) -> Hmac<Sha256> {
    let mut mac =
        <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC takes a key of any length");
    mac.update(DOMAIN);
    mac.update(device_id.as_bytes());
    mac.update(&expires.to_be_bytes());
    mac
}

/// Mint a token for `device_id`, whose row holds `secret_hash`, valid for
/// [`TTL_SECONDS`] from `now`.
pub fn mint(
    master_key: &[u8; 32],
    device_id: Uuid,
    secret_hash: &str,
    now: DateTime<Utc>,
) -> Minted {
    let expires_at = now + Duration::seconds(TTL_SECONDS);
    let expires = expires_at.timestamp();
    let key = mac_key(master_key, secret_hash);
    let mac: [u8; 32] = mac_of(&key, device_id, expires)
        .finalize()
        .into_bytes()
        .into();
    Minted {
        token: format!(
            "{PREFIX}{}_{expires}_{}",
            device_id.simple(),
            hex::encode(mac)
        ),
        // Whole seconds, as the token carries them.
        expires_at: DateTime::from_timestamp(expires, 0).unwrap_or(expires_at),
    }
}

/// Read a token's parts, or `None` for anything that is not one.
pub fn parse(token: &str) -> Option<Presented> {
    let rest = token.strip_prefix(PREFIX)?;
    let mut parts = rest.split('_');
    let (id, expires, mac) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || id.len() != 32 || mac.len() != 64 {
        return None;
    }
    let device_id = Uuid::try_parse(id).ok()?;
    let expires: i64 = expires.parse().ok()?;
    let mut bytes = [0u8; 32];
    hex::decode_to_slice(mac, &mut bytes).ok()?;
    Some(Presented {
        device_id,
        expires,
        mac: bytes,
    })
}

/// The device token in `Authorization: Bearer oxy_dvc_…`, when the request
/// presents one: `Some(Some(_))` parsed, `Some(None)` a device-prefixed bearer
/// that does not parse, `None` no device token at all (another credential, or
/// none, which the ordinary authentication then decides).
pub fn presented(headers: &HeaderMap) -> Option<Option<Presented>> {
    let value = headers.get(http::header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    token.starts_with(PREFIX).then(|| parse(token))
}

/// Whether `presented` was minted for its device from `secret_hash` (the
/// row's **current** one) and is still live at `now`. Constant-time on the
/// MAC; a token claiming more than [`TTL_SECONDS`] of life is refused, so a
/// key that leaked cannot mint a long-lived one that this would accept.
pub fn verify(
    presented: &Presented,
    master_key: &[u8; 32],
    secret_hash: &str,
    now: DateTime<Utc>,
) -> bool {
    let now = now.timestamp();
    if presented.expires <= now || presented.expires > now + TTL_SECONDS + 60 {
        return false;
    }
    let key = mac_key(master_key, secret_hash);
    mac_of(&key, presented.device_id, presented.expires)
        .verify_slice(&presented.mac)
        .is_ok()
}

/// The device a verified token names, as its row says now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenDevice {
    pub id: Uuid,
    pub org_id: Uuid,
    pub location_id: Option<Uuid>,
    pub name: String,
}

/// Resolve a presented token to its device: the row it names, **read now and
/// never cached**, bound, unrevoked, and still holding the secret the token
/// was minted from. `Ok(None)` for every way that fails — one answer, so the
/// route says the same 401 whether the device is unknown, revoked, re-enrolled
/// or the token forged or expired. A database error is `Err`.
pub async fn authenticate(
    db: &sea_orm::DatabaseConnection,
    presented: &Presented,
    master_key: &[u8; 32],
    now: DateTime<Utc>,
) -> Result<Option<TokenDevice>, sea_orm::DbErr> {
    use sea_orm::EntityTrait;
    let Some(row) = entity::org_kiosk_devices::Entity::find_by_id(presented.device_id)
        .one(db)
        .await?
    else {
        return Ok(None);
    };
    if row.revoked_at.is_some() || row.bound_at.is_none() {
        return Ok(None);
    }
    let Some(secret_hash) = row.secret_hash.as_deref() else {
        return Ok(None);
    };
    if !verify(presented, master_key, secret_hash, now) {
        return Ok(None);
    }
    Ok(Some(TokenDevice {
        id: row.id,
        org_id: row.org_id,
        location_id: row.location_id,
        name: row.name,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [7; 32];
    const SECRET: &str = "aa11";

    fn now() -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000, 0).unwrap()
    }

    fn device() -> Uuid {
        Uuid::from_u128(0x4444)
    }

    #[test]
    fn a_minted_token_verifies_for_its_device_until_it_expires() {
        let minted = mint(&KEY, device(), SECRET, now());
        assert_eq!(minted.expires_at, now() + Duration::seconds(TTL_SECONDS));
        let p = parse(&minted.token).expect("parses");
        assert_eq!(p.device_id, device());
        assert!(verify(&p, &KEY, SECRET, now()));
        assert!(verify(
            &p,
            &KEY,
            SECRET,
            minted.expires_at - Duration::seconds(1)
        ));
        assert!(
            !verify(&p, &KEY, SECRET, minted.expires_at),
            "dead at expiry"
        );
    }

    /// A re-enrol writes a new `secret_hash`: every token minted from the old
    /// one stops verifying, with no list of tokens to clear.
    #[test]
    fn a_new_device_secret_kills_every_old_token() {
        let p = parse(&mint(&KEY, device(), SECRET, now()).token).unwrap();
        assert!(!verify(&p, &KEY, "bb22", now()));
    }

    /// The database alone cannot forge one: the key mixes in the master key.
    #[test]
    fn another_master_key_verifies_nothing() {
        let p = parse(&mint(&KEY, device(), SECRET, now()).token).unwrap();
        assert!(!verify(&p, &[8; 32], SECRET, now()));
    }

    /// A token re-pointed at another device, or given a later expiry, fails
    /// its MAC.
    #[test]
    fn a_token_edited_to_another_device_or_a_longer_life_fails() {
        let token = mint(&KEY, device(), SECRET, now()).token;
        let other = token.replace(
            &device().simple().to_string(),
            &Uuid::from_u128(0x5555).simple().to_string(),
        );
        assert!(!verify(&parse(&other).unwrap(), &KEY, SECRET, now()));
        let exp = (now() + Duration::seconds(TTL_SECONDS)).timestamp();
        let later = token.replace(&format!("_{exp}_"), &format!("_{}_", exp + 30));
        assert!(!verify(&parse(&later).unwrap(), &KEY, SECRET, now()));
    }

    /// A token claiming more life than any mint gives is refused before its
    /// MAC is even checked.
    #[test]
    fn a_token_claiming_more_than_its_lifetime_is_refused() {
        let far = now() + Duration::seconds(TTL_SECONDS * 4);
        let p = parse(&mint(&KEY, device(), SECRET, far - Duration::seconds(TTL_SECONDS)).token)
            .unwrap();
        assert!(!verify(&p, &KEY, SECRET, now()));
    }

    #[test]
    fn only_a_device_bearer_is_presented() {
        let token = mint(&KEY, device(), SECRET, now()).token;
        let with = |v: &str| {
            let mut h = HeaderMap::new();
            h.insert(http::header::AUTHORIZATION, v.parse().unwrap());
            presented(&h)
        };
        assert!(matches!(with(&format!("Bearer {token}")), Some(Some(_))));
        assert!(matches!(with(&format!("bearer {token}")), Some(Some(_))));
        assert_eq!(with("Bearer oxy_dvc_garbage"), Some(None));
        assert_eq!(with("Bearer oxy_pat_abc"), None);
        assert_eq!(with(&format!("Basic {token}")), None);
        assert_eq!(presented(&HeaderMap::new()), None);
    }

    /// The token is outside the API-token prefixes the request authenticator
    /// recognises, so every other route reads it as an unknown bearer.
    #[test]
    fn the_request_authenticator_does_not_know_the_prefix() {
        let token = mint(&KEY, device(), SECRET, now()).token;
        assert!(crate::token::format::parse_format(&token).is_none());
    }

    #[test]
    fn debug_never_prints_the_token() {
        let minted = mint(&KEY, device(), SECRET, now());
        assert!(!format!("{minted:?}").contains(&minted.token));
    }
}
