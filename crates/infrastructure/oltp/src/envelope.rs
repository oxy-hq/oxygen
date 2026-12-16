//! Sealing a credential under the master key, through the kernel port the
//! binary installed ([`entity::platform_db::install_platform_db`]), not
//! `oxy-platform` itself. `oxy-server` installs `oxy_platform::ProcessPlatformDb`
//! at boot; a test binary or example that seals or opens one installs it too.
//!
//! Every credential names the row it is stored in, a [`Binding`]: sealed bound
//! (review gap G16), it opens only as that row's. Which framing is written is
//! [`entity::platform_db::binding::WRITE_BOUND`], on since step two; both are
//! read, so a password sealed by an older image, or before the switch, still
//! opens. The framing and the rollout are `entity::platform_db::binding`'s.
//!
//! The error is the platform's, unchanged, so each caller's message reads as it
//! did when this called `oxy_platform::secrets::envelope`.

use ::entity::platform_db::InstalledPlatformDb;
pub(crate) use ::entity::platform_db::binding::Binding;
use oxy_shared::errors::OxyError;

pub(crate) fn seal(at: &Binding, plaintext: &[u8]) -> Result<Vec<u8>, OxyError> {
    ::entity::platform_db::binding::seal(&InstalledPlatformDb::<OxyError>::default(), at, plaintext)
}

pub(crate) fn open(at: &Binding, sealed: &[u8]) -> Result<Vec<u8>, OxyError> {
    ::entity::platform_db::binding::open(&InstalledPlatformDb::<OxyError>::default(), at, sealed)
}
