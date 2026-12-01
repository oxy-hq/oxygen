//! At-rest sealing of camera-domain secrets.
//!
//! Seals through the kernel port the binary installed
//! ([`entity::platform_db::install_platform_db`]), not `oxy-platform`
//! itself: `oxy-server` installs `oxy_platform::ProcessPlatformDb` at boot
//! (`cli::prepare`), and a test binary that seals or opens a device secret
//! installs it too (the shared harness's `fresh_db` does). Nothing installed
//! fails closed: [`seal`] and [`open`] return the port's "not installed"
//! error, so no secret is ever written unsealed or read back unopened. The
//! port's implementation is `oxy_platform::secrets::envelope`, unchanged, so
//! every blob sealed before this went through the port still opens.
//!
//! This adds a 1-byte version prefix. The prefix lets the backfill
//! migration detect "already sealed" rows and skip them, so the migration is
//! idempotent under partial replays.
//!
//! Wire format: `version_byte || envelope_blob` where
//! `envelope_blob = nonce(12) || ciphertext`.
//!
//! Used by `device_registry.device_secret` today. The same helper
//! is the obvious home for any future at-rest secret in this
//! domain (RTSP credential blobs, UniFi API keys held server-side).

use entity::platform_db::{InstalledPlatformDb, PlatformDb};
use oxy_shared::errors::OxyError;

/// Marker for AES-256-GCM sealed payload. Bump (e.g. to `0x02`)
/// if we ever change KDF or AEAD — the open path can fork on
/// the byte before delegating.
const SEAL_VERSION: u8 = 0x01;

/// Seal `plaintext` under the platform master key, prefixed with
/// a version byte. Returns `[version, nonce(12), ciphertext...]`.
pub fn seal(plaintext: &[u8]) -> Result<Vec<u8>, OxyError> {
    seal_with(&InstalledPlatformDb::<OxyError>::default(), plaintext)
}

/// [`seal`] through a port the caller holds, rather than the installed one.
/// The backfill migration seals through it, so its test can hand it a port
/// that is not installed.
pub(crate) fn seal_with(
    port: &dyn PlatformDb<Error = OxyError>,
    plaintext: &[u8],
) -> Result<Vec<u8>, OxyError> {
    let inner = port.seal(plaintext)?;
    let mut out = Vec::with_capacity(1 + inner.len());
    out.push(SEAL_VERSION);
    out.extend(inner);
    Ok(out)
}

/// Open a blob produced by [`seal`]. Errors if the version byte
/// doesn't match — that's the signal the caller should treat the
/// blob as legacy plaintext (or fail, depending on context).
pub fn open(blob: &[u8]) -> Result<Vec<u8>, OxyError> {
    open_with(&InstalledPlatformDb::<OxyError>::default(), blob)
}

/// [`open`] through a port the caller holds.
pub(crate) fn open_with(
    port: &dyn PlatformDb<Error = OxyError>,
    blob: &[u8],
) -> Result<Vec<u8>, OxyError> {
    match blob.first() {
        Some(&SEAL_VERSION) => port.open(&blob[1..]),
        Some(other) => Err(OxyError::SecretManager(format!(
            "unknown seal version byte: 0x{other:02x}"
        ))),
        None => Err(OxyError::SecretManager("empty sealed blob".into())),
    }
}

/// Whether the blob is already sealed under the current version.
/// Used by the backfill migration to skip rows it's already
/// processed on a partial replay.
pub fn looks_sealed(blob: &[u8]) -> bool {
    blob.first() == Some(&SEAL_VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine as _, engine::general_purpose};
    use serial_test::serial;
    use std::sync::Mutex;

    static ENV_MUTEX: Mutex<()> = Mutex::new(());

    /// Sets the test master key and installs the production port, as
    /// `oxy-server` does at boot. The first install wins, so every test
    /// asking again is harmless.
    fn set_test_key() {
        // SAFETY: tests holding ENV_MUTEX serialize set_var.
        unsafe {
            std::env::set_var(
                "OXY_ENCRYPTION_KEY",
                general_purpose::STANDARD.encode([0u8; 32]),
            );
        }
        oxy_platform::ProcessPlatformDb::install();
    }

    #[serial]
    #[test]
    fn round_trip() {
        let _g = ENV_MUTEX.lock().unwrap();
        set_test_key();
        let blob = seal(b"device-secret-32-bytes-go-here..").unwrap();
        assert_eq!(open(&blob).unwrap(), b"device-secret-32-bytes-go-here..");
    }

    #[serial]
    #[test]
    fn looks_sealed_is_true_after_seal() {
        let _g = ENV_MUTEX.lock().unwrap();
        set_test_key();
        let blob = seal(b"x").unwrap();
        assert!(looks_sealed(&blob));
        assert!(!looks_sealed(b"raw-plaintext"));
    }

    #[serial]
    #[test]
    fn open_rejects_plaintext() {
        let _g = ENV_MUTEX.lock().unwrap();
        set_test_key();
        // Raw plaintext shouldn't open as sealed.
        let result = open(b"unsealed bytes here");
        assert!(result.is_err());
    }

    /// A blob sealed the way this module sealed before it went through the
    /// port (`0x01` then `oxy_platform::secrets::envelope::seal`) still
    /// opens, and a blob sealed now opens with the old call: the bytes at
    /// rest did not change.
    #[serial]
    #[test]
    fn seals_and_opens_exactly_as_the_envelope_did() {
        let _g = ENV_MUTEX.lock().unwrap();
        set_test_key();
        let plaintext = b"device-secret-32-bytes-go-here..";

        let mut old = vec![SEAL_VERSION];
        old.extend(oxy_platform::secrets::envelope::seal(plaintext).unwrap());
        assert_eq!(open(&old).unwrap(), plaintext);

        let new = seal(plaintext).unwrap();
        assert_eq!(new[0], SEAL_VERSION);
        assert_eq!(
            oxy_platform::secrets::envelope::open(&new[1..]).unwrap(),
            plaintext
        );
    }

    /// With no port installed, sealing and opening fail with the port's
    /// "not installed" error; nothing falls back to plaintext.
    #[test]
    fn without_a_port_sealing_and_opening_fail_closed() {
        let port = InstalledPlatformDb::<OxyError>::default();
        let seal_err = seal_with(&port, b"x").expect_err("nothing is installed");
        assert!(
            seal_err.to_string().contains("no platform database port"),
            "{seal_err}"
        );
        let open_err =
            open_with(&port, &[SEAL_VERSION, 0, 1, 2]).expect_err("nothing is installed");
        assert!(
            open_err.to_string().contains("no platform database port"),
            "{open_err}"
        );
    }
}
