//! The two workspace secret stores as the kernel's
//! [`SecretResolver`](oxy_config::secret_resolver::SecretResolver) (depth G0c,
//! wave G, G-DESIGN F3), so the config model can resolve its `*_var` fields
//! without naming either store.
//!
//! The stores answer in `OxyError`; the ports answer in `ConfigError` (domain
//! V3-d5), so each impl hands its error over with [`config_error`].

use oxy_config::ConfigError;
use oxy_config::secret_resolver::{SecretResolver, SecretWriter};
use oxy_shared::errors::OxyError;

use crate::secrets::secret_manager::SecretManagerService;
use crate::secrets::store::SecretsManager;

/// A store's `OxyError` as the `ConfigError` the ports answer in, through the
/// kind-code seam, so `OxyError::from_kind` later rebuilds the very variant
/// the store raised.
///
/// Total over what the stores raise: `resolve_secret` raises nothing (the
/// environment and the database store answer `Ok`, the database store's
/// `get_secret` an `Option`), and `upsert_secret` raises `SecretManager`
/// (withheld name, `.env` I/O, validation, encryption, duplicate) and
/// `Database` (connection, query). Every variant in the seam table maps to
/// itself. Any other variant is a store change this crate has not been told
/// about: it is logged and answered as `Runtime` with its text kept, and the
/// round-trip tests name the set it must stay inside.
pub fn config_error(e: OxyError) -> ConfigError {
    if let Some(error) = e
        .kind_parts()
        .and_then(|(kind, message)| ConfigError::from_kind(kind, message))
    {
        return error;
    }
    tracing::warn!(
        category = e.category(),
        "a secret store raised an error outside the config seam; answered as a runtime error"
    );
    ConfigError::Runtime(e.to_string())
}

/// Through the manager's own `resolve_secret`, so withheld names stay withheld.
#[async_trait::async_trait]
impl SecretResolver for SecretsManager {
    async fn resolve_secret(&self, secret_name: &str) -> Result<Option<String>, ConfigError> {
        SecretsManager::resolve_secret(self, secret_name)
            .await
            .map_err(config_error)
    }

    fn withholds(&self, secret_name: &str) -> bool {
        SecretsManager::withholds(self, secret_name)
    }
}

/// The database store alone, as a [`SecretResolver`]: a name it does not hold
/// resolves to `None` (what [`SecretManagerService::get_secret`] answers).
#[async_trait::async_trait]
impl SecretResolver for SecretManagerService {
    async fn resolve_secret(&self, secret_name: &str) -> Result<Option<String>, ConfigError> {
        Ok(self.get_secret(secret_name).await)
    }

    /// The database store withholds nothing; withholding is the manager's.
    fn withholds(&self, _secret_name: &str) -> bool {
        false
    }
}

/// The write side (depth G4a), for the call sites that write a secret.
#[async_trait::async_trait]
impl SecretWriter for SecretsManager {
    async fn upsert_secret(
        &self,
        secret_name: &str,
        secret_value: &str,
        updated_by: uuid::Uuid,
    ) -> Result<(), ConfigError> {
        SecretsManager::upsert_secret(self, secret_name, secret_value, updated_by)
            .await
            .map_err(config_error)
    }
}

#[cfg(test)]
mod tests {
    use oxy_config::ConfigError;
    use oxy_config::secret_resolver::SecretResolver;
    use oxy_shared::errors::OxyError;

    use super::config_error;

    use crate::secrets::store::SecretsManager;

    /// Through the read port alone, a withheld name is reported as withheld
    /// and does not resolve, even though the environment holds it; any other
    /// name resolves.
    #[tokio::test]
    async fn a_withheld_name_is_withheld_and_unresolved_through_the_read_port() {
        // SAFETY: nextest runs each test in its own process.
        unsafe {
            std::env::set_var("G4A2_WITHHELD", "secret");
            std::env::set_var("G4A2_ORDINARY", "fine");
        }
        let manager = SecretsManager::from_environment()
            .unwrap()
            .withholding(["G4A2_WITHHELD".to_string()].into());
        let read: &dyn SecretResolver = &manager;

        assert!(read.withholds("G4A2_WITHHELD"));
        assert_eq!(read.resolve_secret("G4A2_WITHHELD").await.unwrap(), None);
        assert!(!read.withholds("G4A2_ORDINARY"));
        assert_eq!(
            read.resolve_secret("G4A2_ORDINARY")
                .await
                .unwrap()
                .as_deref(),
            Some("fine")
        );
    }

    /// What the stores raise comes back as itself through the port and the
    /// seam: `SecretManager` and `Database` from a write, and the two a
    /// `resolve_config_value` builds, `SecretNotFound` and `ConfigurationError`.
    #[test]
    fn a_store_error_keeps_its_variant_through_the_port() {
        for before in [
            OxyError::SecretManager("`X` is withheld from this context".into()),
            OxyError::Database("Failed to establish connection: refused".into()),
            OxyError::SecretNotFound(Some("X".into())),
            OxyError::ConfigurationError("password or password_var must be specified".into()),
        ] {
            let through = config_error(OxyError::from_kind(
                before.kind_parts().unwrap().0,
                before.kind_parts().unwrap().1,
            ));
            let after = OxyError::from_kind(through.kind(), through.to_string());
            assert_eq!(format!("{after:?}"), format!("{before:?}"));
        }
    }

    /// Outside the seam: kept as text, as a runtime error, never dropped.
    #[test]
    fn an_error_outside_the_seam_is_a_runtime_error_with_its_text() {
        assert_eq!(
            config_error(OxyError::LLMError("kept".into())),
            ConfigError::Runtime("kept".into())
        );
    }
}
