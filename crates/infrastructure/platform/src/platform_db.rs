//! The production [`PlatformDb`]: this process's platform database pool and
//! its master key.

use entity::platform_db::{ConnectFuture, PlatformDb};
use oxy_shared::errors::OxyError;

/// The one production implementation of the kernel port
/// [`entity::platform_db::PlatformDb`]. It holds nothing: each call goes to
/// the process-wide state the free functions read, so a connect shares the
/// one pool [`crate::db::establish_connection`] initializes, and the master
/// key is read when asked for (after boot has installed a KMS key), exactly as
/// [`crate::secrets::master_key_text_for_signing`] and
/// [`crate::secrets::envelope`] read it.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessPlatformDb;

impl ProcessPlatformDb {
    /// Installs this as the process's platform port, the one Airhouse's and
    /// OLTP's late-bound handles forward to
    /// ([`entity::platform_db::install_platform_db`]). `oxy-server` calls it
    /// at boot; a test binary that reaches either through the installed port
    /// calls it too. The first install wins, so calling it again is harmless.
    pub fn install() -> bool {
        entity::platform_db::install_platform_db::<OxyError>(std::sync::Arc::new(Self))
    }
}

impl PlatformDb for ProcessPlatformDb {
    type Error = OxyError;

    fn connect(&self) -> ConnectFuture<'_, OxyError> {
        Box::pin(crate::db::establish_connection())
    }

    fn master_key_text_for_signing(&self) -> Option<String> {
        crate::secrets::master_key_text_for_signing()
    }

    fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, OxyError> {
        crate::secrets::envelope::seal(plaintext)
    }

    fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, OxyError> {
        crate::secrets::envelope::open(sealed)
    }

    fn seal_bound(&self, plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>, OxyError> {
        crate::secrets::envelope::seal_bound(plaintext, aad)
    }

    fn open_bound(&self, sealed: &[u8], aad: &[u8]) -> Result<Vec<u8>, OxyError> {
        crate::secrets::envelope::open_bound(sealed, aad)
    }
}

#[cfg(test)]
mod tests {
    use entity::platform_db::binding::{self, Binding};
    use entity::platform_db::{ConnectFuture, PlatformDb};
    use oxy_shared::errors::OxyError;
    use uuid::Uuid;

    use crate::secrets::envelope;

    /// [`super::ProcessPlatformDb`]'s envelope under a key of the test's own,
    /// so the kernel's binding runs over the real cipher without touching the
    /// process key.
    struct KeyedEnvelope([u8; 32]);

    impl PlatformDb for KeyedEnvelope {
        type Error = OxyError;

        fn connect(&self) -> ConnectFuture<'_, OxyError> {
            Box::pin(async { Err(OxyError::DBError("no database (test)".into())) })
        }

        fn master_key_text_for_signing(&self) -> Option<String> {
            None
        }

        fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, OxyError> {
            envelope::seal_with_key(&self.0, plaintext)
        }

        fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, OxyError> {
            envelope::open_with_key(&self.0, sealed)
        }

        fn seal_bound(&self, plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>, OxyError> {
            envelope::seal_bound_with_key(&self.0, plaintext, aad)
        }

        fn open_bound(&self, sealed: &[u8], aad: &[u8]) -> Result<Vec<u8>, OxyError> {
            envelope::open_bound_with_key(&self.0, sealed, aad)
        }
    }

    /// Over AES-GCM, a bound Airhouse bearer or OLTP password opens only as
    /// its own row and column, and never as unbound: the tag is what tells the
    /// two framings of a bare envelope apart (`entity::platform_db::binding`).
    #[test]
    fn a_bound_envelope_opens_only_as_its_own_row_over_the_real_cipher() {
        let port = KeyedEnvelope([4u8; 32]);
        let (tenant, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let at = Binding::oltp_role(tenant, "oxy_app_shop_rw");
        let sealed = binding::seal_as(true, &port, &at, b"pw").unwrap();
        assert_eq!(binding::open(&port, &at, &sealed).unwrap(), b"pw");
        assert!(port.open(&sealed).is_err(), "a bound value is not unbound");
        for elsewhere in [
            Binding::oltp_role(other, "oxy_app_shop_rw"),
            Binding::oltp_role(tenant, "oxy_app_other_rw"),
            Binding::oltp_branch_role(tenant, "oxy_app_shop_rw"),
            Binding::airhouse_bearer(tenant),
        ] {
            assert!(
                binding::open(&port, &elsewhere, &sealed).is_err(),
                "{elsewhere:?}"
            );
        }
        // Under another key it opens as nothing.
        let wrong = KeyedEnvelope([5u8; 32]);
        assert!(binding::open(&wrong, &at, &sealed).is_err());
    }

    /// The bytes rows written before step two hold, an unbound envelope,
    /// still open as any row's; a new value is written bound to its row.
    #[test]
    fn an_unbound_envelope_still_opens_and_new_values_are_bound() {
        let port = KeyedEnvelope([4u8; 32]);
        let stored = envelope::seal_with_key(&port.0, b"bearer").unwrap();
        for at in [
            Binding::airhouse_bearer(Uuid::from_u128(9)),
            Binding::oltp_tenant_owner(Uuid::from_u128(10)),
        ] {
            assert_eq!(binding::open(&port, &at, &stored).unwrap(), b"bearer");
        }
        let at = Binding::airhouse_bearer(Uuid::nil());
        let written = binding::seal(&port, &at, b"b").unwrap();
        assert!(port.open(&written).is_err(), "a new value is written bound");
        assert_eq!(binding::open(&port, &at, &written).unwrap(), b"b");
    }
}
