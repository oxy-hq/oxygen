//! A [`SecretResolver`] over the process environment for this crate's tests:
//! what `oxy_platform`'s `SecretsManager::from_environment()` resolves to, which
//! the tests used before the model moved below `oxy-platform` (depth G1).

use crate::ConfigError;
use crate::secret_resolver::SecretResolver;
use async_trait::async_trait;

/// Resolves a secret as the environment variable of the same name.
pub(crate) struct EnvSecrets;

#[async_trait]
impl SecretResolver for EnvSecrets {
    async fn resolve_secret(&self, secret_name: &str) -> Result<Option<String>, ConfigError> {
        Ok(std::env::var(secret_name).ok())
    }

    fn withholds(&self, _secret_name: &str) -> bool {
        false
    }
}
