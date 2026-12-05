//! `ConfigError`: the error `oxy-config` returns, so the config language
//! can stop naming the platform's `OxyError` (domain V3-d, `oxy-config ->
//! oxy-shared`).
//!
//! **The seam is a kind code, not a `From`.** Each variant stands for exactly
//! one `OxyError` variant, and [`ConfigError::kind`] returns that variant's
//! existing `OxyError::category()` code. A caller that answers in `OxyError`
//! writes
//!
//! ```ignore
//! .map_err(|e| OxyError::from_kind(e.kind(), e.to_string()))
//! ```
//!
//! and gets back the variant the code built before, with the same payload, so
//! its HTTP status, Sentry category and level, `Display`, and every
//! `match` on it are unchanged. Neither kernel crate names the other: there is
//! no `From` impl, and the round trip is pinned exhaustively by
//! `oxy_config_loader::config::config_error_round_trip_tests`, which sits above both.
//!
//! **`Display` is the payload**, for every variant, so `to_string()` is what
//! `from_kind` rebuilds the `OxyError` from. For the string variants that is
//! also `OxyError`'s own `Display`. `SecretNotFound` is the one that differs:
//! it displays the bare variable name, and `from_kind` rebuilds
//! `OxyError::SecretNotFound(Some(name))`, whose `Display` is the
//! `Some("NAME")` it always was.
//!
//! **A kind code is the variant's category, or a seam code** where two
//! `OxyError` variants share one: `DbError` travels as `db_error`, `Database`
//! as `database`, and each `OxyError` rebuilt from them still reports the
//! category `database` (domain V3-d5).

use thiserror::Error;

#[derive(Error, Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// `OxyError::ConfigurationError`.
    #[error("{0}")]
    Configuration(String),
    /// `OxyError::ArgumentError`.
    #[error("{0}")]
    Argument(String),
    /// `OxyError::RuntimeError`.
    #[error("{0}")]
    Runtime(String),
    /// `OxyError::SerializerError`.
    #[error("{0}")]
    Serializer(String),
    /// `OxyError::SecretManager`.
    #[error("{0}")]
    SecretManager(String),
    /// `OxyError::SecretNotFound(Some(var))`: the variable that named a secret
    /// no store holds. Displays the bare name (see the module docs).
    #[error("{0}")]
    SecretNotFound(String),

    // Domain V3-d5: what the platform's secret stores and the workspace
    // adapters return through this crate's ports (`SecretResolver`,
    // `workspace_source`). `DBError` and `Database` share the category
    // `database`, so each has a seam code of its own (see `kind`).
    /// `OxyError::IOError`.
    #[error("{0}")]
    Io(String),
    /// `OxyError::DBError`. Seam code `db_error`; reports `database`.
    #[error("{0}")]
    DbError(String),
    /// `OxyError::Database`. Seam code `database`; reports `database`.
    #[error("{0}")]
    Database(String),
}

impl ConfigError {
    /// The `OxyError::category()` code of the variant this one stands for.
    /// `OxyError::from_kind` maps it back.
    pub fn kind(&self) -> &'static str {
        match self {
            ConfigError::Configuration(_) => "configuration",
            ConfigError::Argument(_) => "argument",
            ConfigError::Runtime(_) => "runtime",
            ConfigError::Serializer(_) => "serializer",
            ConfigError::SecretManager(_) => "secret_manager",
            ConfigError::SecretNotFound(_) => "secret_not_found",
            ConfigError::Io(_) => "io",
            ConfigError::DbError(_) => "db_error",
            ConfigError::Database(_) => "database",
        }
    }

    /// The inverse of [`ConfigError::kind`]: the variant a kind code names,
    /// carrying `message`, or `None` for a code no variant has. An adapter
    /// that implements one of this crate's ports in `OxyError` writes
    /// `e.kind_parts().and_then(|(k, m)| ConfigError::from_kind(k, m))`.
    pub fn from_kind(kind: &str, message: String) -> Option<ConfigError> {
        let variant: fn(String) -> ConfigError = match kind {
            "configuration" => ConfigError::Configuration,
            "argument" => ConfigError::Argument,
            "runtime" => ConfigError::Runtime,
            "serializer" => ConfigError::Serializer,
            "secret_manager" => ConfigError::SecretManager,
            "secret_not_found" => ConfigError::SecretNotFound,
            "io" => ConfigError::Io,
            "db_error" => ConfigError::DbError,
            "database" => ConfigError::Database,
            _ => return None,
        };
        Some(variant(message))
    }
}
