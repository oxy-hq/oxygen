//! A frontline device's own key, and the proof of possession a device token
//! is minted for (`internal-docs/proposals/edge-authorization.md`, P1, §4).
//!
//! # Why
//!
//! A device token used to be minted from the kiosk cookie alone
//! ([`super::frontline_device_token`]). Two holes followed:
//!
//! - **A copied secret.** A backup, a debug dump or a rooted read of the till's
//!   storage gave anyone the `oxy_kiosk` value, and with it fifteen-minute
//!   tokens until the device was revoked.
//! - **An ambient cookie.** A browser kiosk sends `oxy_kiosk` on every request
//!   to the API's origin, so any page in that browser — another custom app on
//!   the same origin included — could mint a token.
//!
//! Now the device enrols a public key at bind, and a token is minted only for a
//! request signed with the matching private key. A native till keeps that key
//! in Android Keystore, where it cannot be copied off. A device with no key
//! gets no token at all: in practice that is every browser kiosk, because a
//! key in a browser would sit in IndexedDB on the API's origin, where the same
//! custom-app pages could *use* it (§9 of the proposal). Browser kiosks sync
//! under the signed-in person's token, as before device tokens.
//!
//! # The protocol (also `internal-docs/frontline-identity.md`, "A key held
//! on the device")
//!
//! - **Key.** ECDSA P-256, sent at bind as base64 of its DER
//!   `SubjectPublicKeyInfo` ([`DevicePublicKey::parse`]). Stored canonical:
//!   base64url, no padding. Its id is base64url (no padding) of the SHA-256 of
//!   the DER bytes.
//! - **Signed bytes.** [`signing_input`]: six lines joined by `\n` (no trailing
//!   newline), UTF-8: the label `oxy-frontline-device-token:v1`, the method
//!   `POST`, the path `/api/frontline/device/token`, the device id (lowercase,
//!   hyphenated), the Unix time in seconds (decimal) and the nonce.
//! - **Signature.** ECDSA with SHA-256 over those bytes, sent as base64url (no
//!   padding) of either the ASN.1 DER form (what Android's
//!   `SHA256withECDSA` gives) or the 64-byte `r‖s` form (what WebCrypto gives).
//! - **Freshness.** The time must be within [`SKEW_SECONDS`] of the server's,
//!   either way, and the nonce is single-use per device (a database row): a
//!   replay of the same request is refused whatever its signature bytes.
//!
//! The label keeps a mint signature from ever being valid for anything else
//! the same key signs later (decision receipts, P3).

use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::encoding::AsDer;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_ASN1, ECDSA_P256_SHA256_FIXED, ParsedPublicKey};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use uuid::Uuid;

/// The one algorithm a device key may have, as `key_alg` stores it.
pub const ALG: &str = "ES256";

/// The method and path a mint signature covers.
pub const MINT_METHOD: &str = "POST";
pub const MINT_PATH: &str = "/api/frontline/device/token";

/// The first line of every signed mint request.
const LABEL: &str = "oxy-frontline-device-token:v1";

/// How far a signed request's time may be from the server's, either way.
/// Five minutes: a till's network clock is well inside it, and a nonce need
/// only be remembered for twice this, and a minute
/// ([`NONCE_RETENTION_SECONDS`]).
pub const SKEW_SECONDS: i64 = 5 * 60;

/// How long a used nonce is kept. A request is accepted only while its
/// timestamp is within [`SKEW_SECONDS`] of now, so a nonce first seen at `t`
/// can only come back with a timestamp the server would accept until
/// `t + 2 × SKEW_SECONDS`; after that the timestamp check refuses it anyway.
/// A minute more covers whole-second rounding (the timestamp is in seconds,
/// `seen_at` is not) and clock drift between servers.
pub const NONCE_RETENTION_SECONDS: i64 = 2 * SKEW_SECONDS + 60;

/// The nonce: 16 to 128 characters of the base64url alphabet. 32 random bytes
/// as base64url (43 characters) is what a client should send.
const NONCE_MIN: usize = 16;
const NONCE_MAX: usize = 128;

/// The longest public key accepted, as text. A P-256 SPKI is 91 bytes, 122
/// characters of base64; anything near this is not one.
const PUBLIC_KEY_MAX_CHARS: usize = 512;
/// The longest signature accepted, as text (a DER P-256 signature is at most
/// 72 bytes, 96 characters).
const SIGNATURE_MAX_CHARS: usize = 256;

/// Why a public key sent at bind was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("public_key must be base64 of a DER SubjectPublicKeyInfo")]
    NotBase64,
    #[error("public_key must be an ECDSA P-256 key")]
    NotP256,
}

/// A device public key as the row stores it: the canonical DER
/// `SubjectPublicKeyInfo` as base64url without padding, and its id.
#[derive(Clone, PartialEq, Eq)]
pub struct DevicePublicKey {
    pub spki_b64: String,
    pub key_id: String,
}

impl std::fmt::Debug for DevicePublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DevicePublicKey")
            .field("key_id", &self.key_id)
            .finish_non_exhaustive()
    }
}

impl DevicePublicKey {
    /// Read the key a client sent at bind: base64 (standard or URL-safe,
    /// padded or not) of a DER `SubjectPublicKeyInfo` holding an ECDSA P-256
    /// point. The stored form is re-encoded from the parsed key, so two
    /// spellings of one key store the same bytes and the same id.
    pub fn parse(input: &str) -> Result<Self, KeyError> {
        let input = input.trim();
        if input.is_empty() || input.len() > PUBLIC_KEY_MAX_CHARS {
            return Err(KeyError::NotBase64);
        }
        let der = decode_b64(input).ok_or(KeyError::NotBase64)?;
        // A SubjectPublicKeyInfo is a DER SEQUENCE. aws-lc-rs would also take
        // a bare X9.62 point; the protocol names SPKI, so only SPKI is let in.
        if der.first() != Some(&0x30) {
            return Err(KeyError::NotP256);
        }
        let parsed =
            ParsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, &der).map_err(|_| KeyError::NotP256)?;
        let canonical = parsed.as_der().map_err(|_| KeyError::NotP256)?;
        let bytes = canonical.as_ref();
        Ok(Self {
            spki_b64: URL_SAFE_NO_PAD.encode(bytes),
            key_id: URL_SAFE_NO_PAD.encode(digest(&SHA256, bytes).as_ref()),
        })
    }
}

/// base64 in either alphabet, with or without padding.
fn decode_b64(s: &str) -> Option<Vec<u8>> {
    let normal: String = s
        .chars()
        .filter(|c| *c != '=')
        .map(|c| match c {
            '+' => '-',
            '/' => '_',
            c => c,
        })
        .collect();
    URL_SAFE_NO_PAD.decode(normal.as_bytes()).ok()
}

/// The exact bytes a device signs to mint a token for `device_id` at Unix time
/// `ts` (seconds) with `nonce`.
pub fn signing_input(device_id: Uuid, ts: i64, nonce: &str) -> Vec<u8> {
    [
        LABEL,
        MINT_METHOD,
        MINT_PATH,
        &device_id.hyphenated().to_string(),
        &ts.to_string(),
        nonce,
    ]
    .join("\n")
    .into_bytes()
}

/// Whether `nonce` has the shape the protocol asks for.
pub fn valid_nonce(nonce: &str) -> bool {
    (NONCE_MIN..=NONCE_MAX).contains(&nonce.len())
        && nonce
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Whether a request signed at `ts` is fresh at `now` (both Unix seconds).
pub fn fresh(ts: i64, now: i64) -> bool {
    ts.abs_diff(now) <= SKEW_SECONDS.unsigned_abs()
}

/// Whether `signature_b64` is the stored key's (`spki_b64`) signature over
/// `message`. Both signature encodings are tried: a 64-byte value as `r‖s`
/// first, then anything as DER, so a DER signature that happens to be 64
/// bytes long still verifies.
pub fn verify(spki_b64: &str, message: &[u8], signature_b64: &str) -> bool {
    if signature_b64.is_empty() || signature_b64.len() > SIGNATURE_MAX_CHARS {
        return false;
    }
    let (Some(der), Some(sig)) = (decode_b64(spki_b64), decode_b64(signature_b64)) else {
        return false;
    };
    let ok = |alg| {
        ParsedPublicKey::new(alg, &der)
            .map(|k| k.verify_sig(message, &sig).is_ok())
            .unwrap_or(false)
    };
    (sig.len() == 64 && ok(&ECDSA_P256_SHA256_FIXED)) || ok(&ECDSA_P256_SHA256_ASN1)
}

#[cfg(test)]
#[path = "frontline_device_key_tests.rs"]
mod tests;
