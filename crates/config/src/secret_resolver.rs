//! [`SecretResolver`]: resolve a workspace secret by name, as one kernel
//! strategy several crates share. [`SecretWriter`]: write one.
//!
//! The config model's secret-reading methods (a database's `password_var`, a
//! BigQuery `key_json_var`, a DuckLake `ManagedSecret`, …) need only this, and
//! the crates that call them sit below `oxy`, which holds the stores. So the
//! trait lives in the kernel and the stores implement it: `oxy_platform`'s
//! `SecretsManager` (environment, database, or database with an environment
//! fallback, honouring its withheld names) and `SecretManagerService` (the
//! database store alone). Depth G0c, wave G (G-DESIGN F3).
//!
//! Moved here from `oxy-shared` in domain V3-d5, answering in [`ConfigError`]:
//! the config model is this port's main caller. The stores answer in
//! `OxyError` and hand back `ConfigError` through the kind-code seam
//! (`OxyError::kind_parts`, then [`ConfigError::from_kind`]), so
//! `OxyError::from_kind` rebuilds the very variant the store raised.

use async_trait::async_trait;

use crate::error::ConfigError;
use oxy_shared::errors::OxyError;

/// This port in `OxyError`, through the kind-code seam. Interim, for this
/// crate's getters that still answer in `OxyError` (the model's connection
/// fields, managed secrets, headers): domain V3-d3 turns them to
/// `ConfigError` and deletes this.
#[async_trait]
pub(crate) trait InOxyError {
    async fn resolve_secret_oxy(&self, name: &str) -> Result<Option<String>, OxyError>;

    async fn resolve_config_value_oxy(
        &self,
        direct_value: Option<&str>,
        var_name: Option<&str>,
        field_name: &str,
        default: Option<&str>,
    ) -> Result<String, OxyError>;
}

#[async_trait]
impl<T: SecretResolver + ?Sized> InOxyError for T {
    async fn resolve_secret_oxy(&self, name: &str) -> Result<Option<String>, OxyError> {
        self.resolve_secret(name).await.map_err(to_oxy)
    }

    async fn resolve_config_value_oxy(
        &self,
        direct_value: Option<&str>,
        var_name: Option<&str>,
        field_name: &str,
        default: Option<&str>,
    ) -> Result<String, OxyError> {
        self.resolve_config_value(direct_value, var_name, field_name, default)
            .await
            .map_err(to_oxy)
    }
}

fn to_oxy(e: ConfigError) -> OxyError {
    OxyError::from_kind(e.kind(), e.to_string())
}

/// Resolves a secret by name.
#[async_trait]
pub trait SecretResolver: Send + Sync {
    /// The secret's value, or `None` when no such secret is reachable.
    async fn resolve_secret(&self, secret_name: &str) -> Result<Option<String>, ConfigError>;

    /// Whether `secret_name` is withheld from this context: it neither
    /// resolves nor falls back to the environment. A read gate, so it is on
    /// this trait (depth G4a2): a caller with its own environment fallback asks
    /// it before falling back. Required, so no store answers `false` by
    /// accident.
    fn withholds(&self, secret_name: &str) -> bool;

    /// Resolve a config value from either a direct value or a secret reference.
    ///
    /// This is a common pattern used throughout the codebase for config fields that
    /// can be specified directly or via an environment variable reference.
    ///
    /// # Arguments
    /// * `direct_value` - The direct value if specified (e.g., `password` field)
    /// * `var_name` - The environment variable name if specified (e.g., `password_var` field)
    /// * `field_name` - Human-readable field name for error messages
    /// * `default` - Optional default value if neither direct nor var is specified
    ///
    /// # Returns
    /// * `Ok(String)` - The resolved value
    /// * `Err(ConfigError::SecretNotFound)` - If var_name was specified but the secret wasn't found
    /// * `Err(ConfigError::Configuration)` - If no value could be resolved and no default provided
    async fn resolve_config_value(
        &self,
        direct_value: Option<&str>,
        var_name: Option<&str>,
        field_name: &str,
        default: Option<&str>,
    ) -> Result<String, ConfigError> {
        // Try direct value first
        if let Some(value) = direct_value
            && !value.is_empty()
        {
            return Ok(value.to_string());
        }

        // Try resolving from environment variable
        if let Some(var) = var_name
            && !var.is_empty()
        {
            let resolved = self.resolve_secret(var).await?;
            if let Some(res) = resolved {
                return Ok(res);
            }
            return Err(ConfigError::SecretNotFound(var.to_string()));
        }

        // Fall back to default if provided
        if let Some(def) = default {
            return Ok(def.to_string());
        }

        // No value found
        Err(ConfigError::Configuration(format!(
            "{} or {}_var must be specified",
            field_name, field_name
        )))
    }
}

/// Writes a workspace secret.
///
/// Separate from [`SecretResolver`] on purpose (depth G4a): a workspace source
/// hands out only the read side, so the few call sites that write a secret (a
/// rotated OAuth token, an OLTP credential) take this port explicitly and are
/// visible as writers in their signatures. `oxy_platform`'s `SecretsManager`
/// implements it.
#[async_trait]
pub trait SecretWriter: Send + Sync {
    /// Create or replace `secret_name`, recorded as written by `updated_by`.
    /// Refused for a name [`SecretResolver::withholds`] reports.
    async fn upsert_secret(
        &self,
        secret_name: &str,
        secret_value: &str,
        updated_by: uuid::Uuid,
    ) -> Result<(), ConfigError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Knows one secret, `HAVE`.
    struct One;

    #[async_trait]
    impl SecretResolver for One {
        async fn resolve_secret(&self, name: &str) -> Result<Option<String>, ConfigError> {
            Ok((name == "HAVE").then(|| "value".to_string()))
        }

        fn withholds(&self, _: &str) -> bool {
            false
        }
    }

    #[tokio::test]
    async fn a_direct_value_wins_then_the_var_then_the_default() {
        let r = One;
        assert_eq!(
            r.resolve_config_value(Some("d"), Some("HAVE"), "f", None)
                .await
                .unwrap(),
            "d"
        );
        assert_eq!(
            r.resolve_config_value(Some(""), Some("HAVE"), "f", None)
                .await
                .unwrap(),
            "value"
        );
        assert_eq!(
            r.resolve_config_value(None, None, "f", Some("def"))
                .await
                .unwrap(),
            "def"
        );
    }

    #[tokio::test]
    async fn a_named_but_missing_secret_is_named_and_nothing_at_all_is_a_config_error() {
        let r = One;
        assert!(matches!(
            r.resolve_config_value(None, Some("MISSING"), "f", Some("def")).await,
            Err(ConfigError::SecretNotFound(name)) if name == "MISSING"
        ));
        assert!(matches!(
            r.resolve_config_value(None, None, "password", None).await,
            Err(ConfigError::Configuration(msg)) if msg == "password or password_var must be specified"
        ));
    }
}
