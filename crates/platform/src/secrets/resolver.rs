//! The two workspace secret stores as the kernel's
//! [`SecretResolver`](oxy_shared::secret_resolver::SecretResolver) (depth G0c,
//! wave G, G-DESIGN F3), so the config model can resolve its `*_var` fields
//! without naming either store.

use oxy_shared::errors::OxyError;
use oxy_shared::secret_resolver::SecretResolver;

use crate::secrets::secret_manager::SecretManagerService;
use crate::secrets::store::SecretsManager;

/// Through the manager's own `resolve_secret`, so withheld names stay withheld.
#[async_trait::async_trait]
impl SecretResolver for SecretsManager {
    async fn resolve_secret(&self, secret_name: &str) -> Result<Option<String>, OxyError> {
        SecretsManager::resolve_secret(self, secret_name).await
    }
}

/// The database store alone, as a [`SecretResolver`]: a name it does not hold
/// resolves to `None` (what [`SecretManagerService::get_secret`] answers).
#[async_trait::async_trait]
impl SecretResolver for SecretManagerService {
    async fn resolve_secret(&self, secret_name: &str) -> Result<Option<String>, OxyError> {
        Ok(self.get_secret(secret_name).await)
    }
}
