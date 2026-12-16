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
//! A 1-byte version prefix says how the rest was sealed, and lets the backfill
//! migration detect "already sealed" rows and skip them, so the migration is
//! idempotent under partial replays.
//!
//! | First byte | Then |
//! | --- | --- |
//! | `0x01` | the envelope, bound to nothing |
//! | `0x02` | the envelope, bound to the row's `device_id` (review gap G16) |
//!
//! A bound secret is sealed with
//! [`Binding::camera_device_secret`] as AES-GCM associated data
//! ([`entity::platform_db::binding`]), so a secret copied onto another device's
//! row does not open there. Both are always read; which one is written is
//! [`entity::platform_db::binding::WRITE_BOUND`]: off in the release that first
//! read `0x02`, so a rolling deploy's older pods and a reverted image still
//! read every row, and on since the release after it, which writes `0x02`.
//!
//! Wire format: `version_byte || envelope_blob` where
//! `envelope_blob = nonce(12) || ciphertext`.
//!
//! Used by `device_registry.device_secret` today. The same helper
//! is the obvious home for any future at-rest secret in this
//! domain (RTSP credential blobs, UniFi API keys held server-side).

use entity::platform_db::binding::{Binding, WRITE_BOUND};
use entity::platform_db::{InstalledPlatformDb, PlatformDb};
use oxy_shared::errors::OxyError;
use uuid::Uuid;

/// Marker for an AES-256-GCM sealed payload bound to nothing.
const SEAL_VERSION: u8 = 0x01;
/// Marker for an AES-256-GCM sealed payload bound to its `device_id`.
const BOUND_SEAL_VERSION: u8 = 0x02;

/// Seal `plaintext` as `device_id`'s secret under the platform master key,
/// prefixed with a version byte. Returns `[version, nonce(12), ciphertext...]`.
pub fn seal(device_id: Uuid, plaintext: &[u8]) -> Result<Vec<u8>, OxyError> {
    seal_with(
        &InstalledPlatformDb::<OxyError>::default(),
        device_id,
        plaintext,
    )
}

/// [`seal`] through a port the caller holds, rather than the installed one.
/// The backfill migration seals through it, so its test can hand it a port
/// that is not installed.
pub(crate) fn seal_with(
    port: &dyn PlatformDb<Error = OxyError>,
    device_id: Uuid,
    plaintext: &[u8],
) -> Result<Vec<u8>, OxyError> {
    seal_as(WRITE_BOUND, port, device_id, plaintext)
}

fn seal_as(
    bound: bool,
    port: &dyn PlatformDb<Error = OxyError>,
    device_id: Uuid,
    plaintext: &[u8],
) -> Result<Vec<u8>, OxyError> {
    let (version, inner) = if bound {
        let at = Binding::camera_device_secret(device_id);
        (
            BOUND_SEAL_VERSION,
            port.seal_bound(plaintext, at.associated_data())?,
        )
    } else {
        (SEAL_VERSION, port.seal(plaintext)?)
    };
    let mut out = Vec::with_capacity(1 + inner.len());
    out.push(version);
    out.extend(inner);
    Ok(out)
}

/// Open `device_id`'s blob produced by [`seal`]. Errors if the version byte
/// is neither — that's the signal the caller should treat the blob as
/// legacy plaintext (or fail, depending on context) — or if a bound blob was
/// sealed for another device.
pub fn open(device_id: Uuid, blob: &[u8]) -> Result<Vec<u8>, OxyError> {
    open_with(&InstalledPlatformDb::<OxyError>::default(), device_id, blob)
}

/// [`open`] through a port the caller holds.
pub(crate) fn open_with(
    port: &dyn PlatformDb<Error = OxyError>,
    device_id: Uuid,
    blob: &[u8],
) -> Result<Vec<u8>, OxyError> {
    match blob.split_first() {
        Some((&SEAL_VERSION, rest)) => port.open(rest),
        Some((&BOUND_SEAL_VERSION, rest)) => port.open_bound(
            rest,
            Binding::camera_device_secret(device_id).associated_data(),
        ),
        Some((other, _)) => Err(OxyError::SecretManager(format!(
            "unknown seal version byte: 0x{other:02x}"
        ))),
        None => Err(OxyError::SecretManager("empty sealed blob".into())),
    }
}

/// Whether the blob is already sealed, bound or not.
/// Used by the backfill migration to skip rows it's already
/// processed on a partial replay.
pub fn looks_sealed(blob: &[u8]) -> bool {
    matches!(
        blob.first(),
        Some(&SEAL_VERSION) | Some(&BOUND_SEAL_VERSION)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine as _, engine::general_purpose};
    use serial_test::serial;
    use std::sync::Mutex;

    static ENV_MUTEX: Mutex<()> = Mutex::new(());

    const DEVICE: Uuid = Uuid::from_u128(0xd1);
    const OTHER_DEVICE: Uuid = Uuid::from_u128(0xd2);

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
        let blob = seal(DEVICE, b"device-secret-32-bytes-go-here..").unwrap();
        assert_eq!(
            open(DEVICE, &blob).unwrap(),
            b"device-secret-32-bytes-go-here.."
        );
    }

    #[serial]
    #[test]
    fn looks_sealed_is_true_after_seal() {
        let _g = ENV_MUTEX.lock().unwrap();
        set_test_key();
        let blob = seal(DEVICE, b"x").unwrap();
        assert!(looks_sealed(&blob));
        assert!(!looks_sealed(b"raw-plaintext"));
    }

    #[serial]
    #[test]
    fn open_rejects_plaintext() {
        let _g = ENV_MUTEX.lock().unwrap();
        set_test_key();
        // Raw plaintext shouldn't open as sealed.
        let result = open(DEVICE, b"unsealed bytes here");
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
        assert_eq!(open(DEVICE, &old).unwrap(), plaintext);

        let port = InstalledPlatformDb::<OxyError>::default();
        let new = seal_as(false, &port, DEVICE, plaintext).unwrap();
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
        let seal_err = seal_with(&port, DEVICE, b"x").expect_err("nothing is installed");
        assert!(
            seal_err.to_string().contains("no platform database port"),
            "{seal_err}"
        );
        let open_err =
            open_with(&port, DEVICE, &[SEAL_VERSION, 0, 1, 2]).expect_err("nothing is installed");
        assert!(
            open_err.to_string().contains("no platform database port"),
            "{open_err}"
        );
    }

    /// A bound secret (`0x02`) opens only as its own device's: copied onto
    /// another device's row, or relabelled as unbound, it does not open.
    #[serial]
    #[test]
    fn a_bound_secret_opens_only_for_its_own_device() {
        let _g = ENV_MUTEX.lock().unwrap();
        set_test_key();
        let port = InstalledPlatformDb::<OxyError>::default();
        let blob = seal_as(true, &port, DEVICE, b"device-secret").unwrap();
        assert_eq!(blob[0], BOUND_SEAL_VERSION);
        assert!(looks_sealed(&blob));
        assert_eq!(open(DEVICE, &blob).unwrap(), b"device-secret");
        assert!(open(OTHER_DEVICE, &blob).is_err());
        let mut relabelled = blob.clone();
        relabelled[0] = SEAL_VERSION;
        assert!(open(DEVICE, &relabelled).is_err());
    }

    /// An unbound secret (`0x01`), what rows written before step two hold,
    /// still opens whichever device reads it.
    #[serial]
    #[test]
    fn an_unbound_secret_still_opens_anywhere() {
        let _g = ENV_MUTEX.lock().unwrap();
        set_test_key();
        let port = InstalledPlatformDb::<OxyError>::default();
        let blob = seal_as(false, &port, DEVICE, b"device-secret").unwrap();
        assert_eq!(blob[0], SEAL_VERSION);
        assert_eq!(open(OTHER_DEVICE, &blob).unwrap(), b"device-secret");
    }

    /// Step two: a new secret is written bound to its device (`0x02`).
    #[serial]
    #[test]
    fn new_secrets_are_written_bound() {
        let _g = ENV_MUTEX.lock().unwrap();
        set_test_key();
        let blob = seal(DEVICE, b"device-secret").unwrap();
        assert_eq!(blob[0], BOUND_SEAL_VERSION);
        assert_eq!(open(DEVICE, &blob).unwrap(), b"device-secret");
        assert!(open(OTHER_DEVICE, &blob).is_err());
    }
}
