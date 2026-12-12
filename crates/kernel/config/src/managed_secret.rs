//! [`ManagedSecret`]: a config field that names a secret rather than holding
//! it. Moved here from `oxy::service::secret_manager` in depth G1 (wave G),
//! beside the config types that use it; its lookups take the kernel
//! [`SecretResolver`], which `oxy_platform`'s `SecretManagerService` (the
//! database store) and `SecretsManager` (environment and/or database)
//! implement, so every existing call site passes its store unchanged.

use secrecy::{ExposeSecret, SecretString};
use std::fmt;

use crate::ConfigError;
use crate::secret_resolver::SecretResolver;

/// A managed secret that holds a reference to a secret key variable.
///
/// This type can be deserialized directly from a string in YAML/JSON configs:
/// ```yaml
/// secret: AWS_S3_SECRET
/// ```
///
/// The actual secret value is retrieved via the `expose` method which
/// looks up the secret from either `SecretManagerService` (database) or
/// `SecretsManager` (supports both env vars and database).
#[derive(Clone)]
pub struct ManagedSecret {
    key_var: String,
}

impl ManagedSecret {
    /// Create a new ManagedSecret with the given key variable name.
    pub fn new(key_var: impl Into<String>) -> Self {
        Self {
            key_var: key_var.into(),
        }
    }

    /// Get the key variable name.
    pub fn key_var(&self) -> &str {
        &self.key_var
    }

    /// Expose the secret value by looking it up from the SecretManagerService.
    ///
    /// Returns the secret wrapped in a `SecretString` for safe handling.
    pub async fn expose(
        &self,
        secret_manager: &dyn SecretResolver,
    ) -> Result<SecretString, ConfigError> {
        secret_manager
            .resolve_secret(&self.key_var)
            .await?
            .map(SecretString::from)
            .ok_or_else(|| {
                ConfigError::SecretManager(format!("Secret '{}' not found", self.key_var))
            })
    }

    /// Expose the secret value as a plain string using SecretManagerService.
    ///
    /// Use this when you need the raw string value. Prefer `expose()` when possible
    /// to keep the secret wrapped in `SecretString`.
    pub async fn expose_str(
        &self,
        secret_manager: &dyn SecretResolver,
    ) -> Result<String, ConfigError> {
        let secret = self.expose(secret_manager).await?;
        Ok(secret.expose_secret().to_string())
    }

    /// Expose the secret value using the SecretsManager adapter.
    ///
    /// This is the preferred method as it supports both environment variables
    /// and database-backed secrets.
    pub async fn expose_with_adapter(
        &self,
        secrets_manager: &dyn SecretResolver,
    ) -> Result<SecretString, ConfigError> {
        secrets_manager
            .resolve_secret(&self.key_var)
            .await?
            .map(SecretString::from)
            .ok_or_else(|| {
                ConfigError::SecretManager(format!("Secret '{}' not found", self.key_var))
            })
    }

    /// Expose the secret value as a plain string using the SecretsManager adapter.
    pub async fn expose_str_with_adapter(
        &self,
        secrets_manager: &dyn SecretResolver,
    ) -> Result<String, ConfigError> {
        secrets_manager
            .resolve_secret(&self.key_var)
            .await?
            .ok_or_else(|| {
                ConfigError::SecretManager(format!("Secret '{}' not found", self.key_var))
            })
    }
}

impl fmt::Debug for ManagedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Don't expose the key_var in debug output for security
        f.debug_struct("ManagedSecret")
            .field("key_var", &"[REDACTED]")
            .finish()
    }
}

impl fmt::Display for ManagedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ManagedSecret({})", self.key_var)
    }
}

// Deserialize directly from a string
impl<'de> serde::Deserialize<'de> for ManagedSecret {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let key_var = String::deserialize(deserializer)?;
        Ok(ManagedSecret { key_var })
    }
}

// Serialize as a string
impl serde::Serialize for ManagedSecret {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.key_var)
    }
}

impl schemars::JsonSchema for ManagedSecret {
    fn schema_name() -> String {
        "ManagedSecret".to_string()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        // ManagedSecret is serialized as a string (the key_var name)
        <String as schemars::JsonSchema>::json_schema(generator)
    }
}
