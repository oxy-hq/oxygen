//! AES-256-GCM envelope sealing with the platform master key.
//!
//! The wire format is `nonce(12 bytes) || ciphertext`. Encrypted blobs are
//! self-describing for the nonce; rotation lives outside this layer (e.g.
//! `org_secrets.key_version`) when callers need it.
//!
//! Used by [`crate::secrets::OrgSecretsService`] for per-org secrets, and
//! by other crates that need to seal a small value (Airhouse SA bearers,
//! GitHub OAuth tokens, …) under the same master key.
//!
//! [`seal_bound_with_key`] and [`open_bound_with_key`] add associated data:
//! bytes that are not stored in the blob but must be given again, exactly, to
//! open it. A tenant's secret is sealed with its tenant and name as that data
//! ([`super::binding`]), so its blob does not open as any other row's.

use aes_gcm::aead::{Aead, Generate, Nonce as AeadNonce, Payload};
use aes_gcm::{Aes256Gcm, Key, KeyInit, Nonce};
use oxy_shared::errors::OxyError;

use super::encryption::get_encryption_key;

const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

/// Seal `plaintext` under the platform master key. Returns `nonce || ct`.
pub fn seal(plaintext: &[u8]) -> Result<Vec<u8>, OxyError> {
    seal_with_key(&get_encryption_key(), plaintext)
}

/// [`seal`] under a key the caller already holds, rather than the one the
/// loader finds. For the boot check (`super::key_check`) and its tests.
pub fn seal_with_key(key: &[u8; 32], plaintext: &[u8]) -> Result<Vec<u8>, OxyError> {
    seal_bound_with_key(key, plaintext, b"")
}

/// [`seal_with_key`] with associated data `aad`: the blob opens only through
/// [`open_bound_with_key`] given the same `aad`. Empty `aad` is [`seal_with_key`].
pub fn seal_bound_with_key(
    key: &[u8; 32],
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, OxyError> {
    let cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::from(*key));
    let nonce = AeadNonce::<Aes256Gcm>::generate();
    let payload = Payload {
        msg: plaintext,
        aad,
    };
    let ciphertext = cipher
        .encrypt(&nonce, payload)
        .map_err(|e| OxyError::SecretManager(format!("encrypt failed: {e}")))?;
    let mut out = Vec::with_capacity(NONCE_LEN + ciphertext.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// [`seal_bound_with_key`] under the platform master key: what
/// [`crate::ProcessPlatformDb`] seals a bound value with.
pub fn seal_bound(plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>, OxyError> {
    seal_bound_with_key(&get_encryption_key(), plaintext, aad)
}

/// Open a blob produced by [`seal`].
pub fn open(blob: &[u8]) -> Result<Vec<u8>, OxyError> {
    open_with_key(&get_encryption_key(), blob)
}

/// [`open`] with a key the caller already holds.
pub fn open_with_key(key: &[u8; 32], blob: &[u8]) -> Result<Vec<u8>, OxyError> {
    open_bound_with_key(key, blob, b"")
}

/// [`open_bound_with_key`] under the platform master key.
pub fn open_bound(blob: &[u8], aad: &[u8]) -> Result<Vec<u8>, OxyError> {
    open_bound_with_key(&get_encryption_key(), blob, aad)
}

/// Open a blob [`seal_bound_with_key`] produced with the same `aad`.
pub fn open_bound_with_key(key: &[u8; 32], blob: &[u8], aad: &[u8]) -> Result<Vec<u8>, OxyError> {
    if blob.len() < NONCE_LEN + TAG_LEN {
        return Err(OxyError::SecretManager("ciphertext too short".into()));
    }
    let (nonce_bytes, ct) = blob.split_at(NONCE_LEN);
    let cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::from(*key));
    let nonce = <&Nonce<_>>::try_from(nonce_bytes)
        .map_err(|_| OxyError::SecretManager("ciphertext has a malformed nonce".to_string()))?;
    cipher
        .decrypt(nonce, Payload { msg: ct, aad })
        .map_err(|e| OxyError::SecretManager(format!("decrypt failed: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine as _, engine::general_purpose};
    use std::sync::Mutex;

    static ENV_MUTEX: Mutex<()> = Mutex::new(());

    fn set_test_key() {
        // SAFETY: single-threaded test guarded by ENV_MUTEX.
        unsafe {
            std::env::set_var(
                "OXY_ENCRYPTION_KEY",
                general_purpose::STANDARD.encode([0u8; 32]),
            );
        }
    }

    #[test]
    fn round_trip_bytes() {
        let _g = ENV_MUTEX.lock().unwrap();
        set_test_key();
        let blob = seal(b"hello world").unwrap();
        assert_eq!(open(&blob).unwrap(), b"hello world");
    }

    #[test]
    fn nonce_is_unique_per_call() {
        let _g = ENV_MUTEX.lock().unwrap();
        set_test_key();
        assert_ne!(seal(b"x").unwrap(), seal(b"x").unwrap());
    }

    #[test]
    fn open_rejects_truncated_blob() {
        let _g = ENV_MUTEX.lock().unwrap();
        set_test_key();
        assert!(open(&[0u8; 5]).is_err());
    }

    #[test]
    fn a_bound_blob_opens_only_with_the_same_associated_data() {
        let key = [3u8; 32];
        let blob = seal_bound_with_key(&key, b"v", b"tenant-a").unwrap();
        assert_eq!(open_bound_with_key(&key, &blob, b"tenant-a").unwrap(), b"v");
        assert!(open_bound_with_key(&key, &blob, b"tenant-b").is_err());
        assert!(open_with_key(&key, &blob).is_err());
        // Unbound is bound to nothing: the empty data, and only that.
        let plain = seal_with_key(&key, b"v").unwrap();
        assert_eq!(open_bound_with_key(&key, &plain, b"").unwrap(), b"v");
        assert!(open_bound_with_key(&key, &plain, b"tenant-a").is_err());
    }

    #[test]
    fn open_rejects_tampered_blob() {
        let _g = ENV_MUTEX.lock().unwrap();
        set_test_key();
        let mut blob = seal(b"sensitive").unwrap();
        // Flip a byte in the ciphertext (after the 12-byte nonce).
        blob[NONCE_LEN] ^= 0x01;
        assert!(open(&blob).is_err());
    }
}
