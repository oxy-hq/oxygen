use std::sync::{PoisonError, TryLockError};

use crate::semantic_error::SemanticLayerError;
use ::http::StatusCode;
use thiserror::Error;
use tokio::{sync::mpsc::error::SendError, task::JoinError};

#[derive(Error, Debug)]
pub enum OxyError {
    #[error("{0}")]
    ConfigurationError(String),
    #[error("{0}")]
    ArgumentError(String),
    #[error("{0}")]
    RuntimeError(String),
    #[error("{0}")]
    LLMError(String),
    #[error("{0}")]
    AgentError(String),
    #[error("{0}")]
    AnonymizerError(String),
    #[error("{0}")]
    SerializerError(String),
    #[error("{0}")]
    IOError(String),
    #[error("{0}")]
    DBError(String),
    /// A database call that never reached a usable connection — the statement
    /// was never sent. Split out of [`OxyError::DBError`] so the distinction
    /// survives the point where a `DbErr` becomes a string: the two need
    /// opposite people, and by the time a handler is rendering a 500 there is
    /// nothing typed left to ask. Classify with `oxy_platform::db::DbFailure`
    /// while the `DbErr` is still in hand, then carry the verdict in the
    /// variant.
    #[error("{0}")]
    DatabaseUnreachable(String),
    /// A backend that refused for lack of room right now, not because of the
    /// request: a warehouse answering SQLSTATE `53300` (too many connections,
    /// or Airhouse's live tenant-instance cap) or `57P03` (cannot connect
    /// now). The same request a moment later can succeed, so it answers `503`
    /// and the caller retries with backoff; a `400` would blame the request.
    #[error("{0}")]
    AtCapacity(String),
    #[error("{0}")]
    Database(String),
    #[error("{0}")]
    SecretManager(String),
    #[error("{0:?}")]
    SecretNotFound(Option<String>),
    #[error("{0}")]
    AuthenticationError(String),
    #[error("{0}")]
    AuthorizationError(String),
    #[error("{0}")]
    ValidationError(String),
    #[error("Missing required filter: {filter}")]
    MissingRequiredFilter { filter: String },
    #[error("Unsupported filter: {filter}")]
    UnsupportedFilter { filter: String },
    #[error("Invalid type for filter '{filter}': expected {expected}, got {actual}. {details}")]
    InvalidFilterType {
        filter: String,
        expected: String,
        actual: String,
        details: String,
    },
    #[error(
        "Filter size limit exceeded for database '{database}': {size_bytes} bytes exceeds limit of {limit_bytes} bytes"
    )]
    FilterSizeLimitExceeded {
        database: String,
        size_bytes: usize,
        limit_bytes: usize,
    },
    #[error("{0}")]
    CryptographyError(String),
    #[error("{0}")]
    InitializationError(String),
    #[error("{0}")]
    JobError(String),
    #[error("{0}")]
    SemanticLayerError(#[from] SemanticLayerError),
    #[error("Error when calling {handle}:\n{msg}")]
    ToolCallError {
        call_id: String,
        handle: String,
        param: String,
        msg: String,
    },
}

impl OxyError {
    /// Get the error category for Sentry tagging
    pub fn category(&self) -> &'static str {
        match self {
            OxyError::ConfigurationError(_) => "configuration",
            OxyError::ArgumentError(_) => "argument",
            OxyError::RuntimeError(_) => "runtime",
            OxyError::LLMError(_) => "llm",
            OxyError::AgentError(_) => "agent",
            OxyError::AnonymizerError(_) => "anonymizer",
            OxyError::SerializerError(_) => "serializer",
            OxyError::IOError(_) => "io",
            OxyError::DBError(_) => "database",
            OxyError::DatabaseUnreachable(_) => "database_unreachable",
            OxyError::AtCapacity(_) => "at_capacity",
            OxyError::Database(_) => "database",
            OxyError::SecretManager(_) => "secret_manager",
            OxyError::SecretNotFound(_) => "secret_not_found",
            OxyError::AuthenticationError(_) => "authentication",
            OxyError::AuthorizationError(_) => "authorization",
            OxyError::ValidationError(_) => "validation",
            OxyError::MissingRequiredFilter { .. } => "filter_validation",
            OxyError::UnsupportedFilter { .. } => "filter_validation",
            OxyError::InvalidFilterType { .. } => "filter_validation",
            OxyError::FilterSizeLimitExceeded { .. } => "filter_validation",
            OxyError::CryptographyError(_) => "cryptography",
            OxyError::InitializationError(_) => "initialization",
            OxyError::JobError(_) => "job",
            OxyError::ToolCallError { .. } => "tool_call",
            OxyError::SemanticLayerError(semantic_layer_error) => match semantic_layer_error {
                SemanticLayerError::VariableError(_) => "semantic_variable",
                SemanticLayerError::ConfigurationError(_) => "semantic_configuration",
                SemanticLayerError::ValidationError(_) => "semantic_validation",
                SemanticLayerError::ParsingError(_) => "semantic_parsing",
                SemanticLayerError::IOError(_) => "semantic_io",
            },
        }
    }

    /// The level the Sentry issue for this error is filed at: `WARN` files a
    /// `warning` issue, `ERROR` an `error` one. A `tracing::Level` rather than a
    /// `sentry::Level` so this crate needs no Sentry SDK; see `report_to_sentry`.
    pub fn sentry_level(&self) -> tracing::Level {
        match self {
            OxyError::ConfigurationError(_) => tracing::Level::WARN,
            OxyError::ArgumentError(_) => tracing::Level::WARN,
            OxyError::RuntimeError(_) => tracing::Level::ERROR,
            OxyError::LLMError(_) => tracing::Level::ERROR,
            OxyError::AgentError(_) => tracing::Level::ERROR,
            OxyError::AnonymizerError(_) => tracing::Level::ERROR,
            OxyError::SerializerError(_) => tracing::Level::ERROR,
            OxyError::IOError(_) => tracing::Level::ERROR,
            OxyError::DBError(_) => tracing::Level::ERROR,
            OxyError::DatabaseUnreachable(_) => tracing::Level::ERROR,
            OxyError::AtCapacity(_) => tracing::Level::WARN,
            OxyError::Database(_) => tracing::Level::ERROR,
            OxyError::SecretManager(_) => tracing::Level::ERROR,
            OxyError::SecretNotFound(_) => tracing::Level::WARN,
            OxyError::AuthenticationError(_) => tracing::Level::WARN,
            OxyError::AuthorizationError(_) => tracing::Level::WARN,
            OxyError::ValidationError(_) => tracing::Level::WARN,
            OxyError::MissingRequiredFilter { .. } => tracing::Level::WARN,
            OxyError::UnsupportedFilter { .. } => tracing::Level::WARN,
            OxyError::InvalidFilterType { .. } => tracing::Level::WARN,
            OxyError::FilterSizeLimitExceeded { .. } => tracing::Level::WARN,
            OxyError::CryptographyError(_) => tracing::Level::ERROR,
            OxyError::InitializationError(_) => tracing::Level::ERROR,
            OxyError::JobError(_) => tracing::Level::ERROR,
            OxyError::ToolCallError { .. } => tracing::Level::ERROR,
            OxyError::SemanticLayerError(_semantic_layer_error) => tracing::Level::WARN,
        }
    }
}

/// Rebuilds an `OxyError` variant from its payload.
type Rebuild = fn(String) -> OxyError;

/// The kind codes [`OxyError::from_kind`] maps back, each to exactly one
/// variant. Only codes a lower crate's own error returns are here
/// (`oxy_config::ConfigError::kind`). A code is the variant's
/// [`OxyError::category`] where that names one variant; where several
/// variants share a category, each gets a **seam code** of its own, used by
/// `kind()`/`from_kind` alone and never reported: `DBError` and `Database`
/// both report `database`, and travel as `db_error` and `database` (domain
/// V3-d5). The rebuilt error still reports its own category, status and level.
/// A table rather than a `match` so the lookup stays one branch: the codes are
/// data, and `impl OxyError` is recorded at wmc 69 against 60.
const FROM_KIND: &[(&str, Rebuild)] = &[
    ("configuration", OxyError::ConfigurationError),
    ("argument", OxyError::ArgumentError),
    ("runtime", OxyError::RuntimeError),
    ("serializer", OxyError::SerializerError),
    ("secret_manager", OxyError::SecretManager),
    ("secret_not_found", secret_not_found),
    // Domain V3-d5: what the secret stores and the workspace adapters return
    // through oxy-config's ports.
    ("io", OxyError::IOError),
    ("db_error", OxyError::DBError),
    ("database", OxyError::Database),
];

fn secret_not_found(var: String) -> OxyError {
    OxyError::SecretNotFound(Some(var))
}

/// Whether [`OxyError::from_kind`] maps `kind` back to a variant of its own,
/// rather than falling back to `RuntimeError`. For the round-trip test, which
/// asserts no in-tree kind takes the fallback.
pub fn is_known_kind(kind: &str) -> bool {
    FROM_KIND.iter().any(|(code, _)| *code == kind)
}

impl OxyError {
    /// The `OxyError` a lower crate's error stands for, from its kind code
    /// (the variant's [`OxyError::category`]) and its message (the variant's
    /// payload). The seam that lets a kernel crate below this one return its
    /// own error without a `From` impl in either crate:
    /// `.map_err(|e| OxyError::from_kind(e.kind(), e.to_string()))`.
    ///
    /// An unknown code is a bug in the lower crate's `kind()`: it is logged and
    /// answered as `RuntimeError`, never dropped. The round-trip test pins
    /// every in-tree code to the table, so none takes that path.
    pub fn from_kind(kind: &str, message: String) -> OxyError {
        match FROM_KIND.iter().find(|(code, _)| *code == kind) {
            Some((_, rebuild)) => rebuild(message),
            None => {
                tracing::warn!(kind, "unknown error kind code; answered as a runtime error");
                OxyError::RuntimeError(message)
            }
        }
    }

    /// The inverse of [`OxyError::from_kind`]: this error's kind code and
    /// payload, for a variant in the `from_kind` table, or `None` for any
    /// other. An adapter that implements a lower crate's port with code that
    /// answers in `OxyError` uses it to hand back that crate's error
    /// (`oxy_config::ConfigError::from_kind`), and `from_kind` later rebuilds
    /// this very variant. The payload is the variant's field, not its
    /// `Display`: `SecretNotFound(Some(var))` gives `var`.
    pub fn kind_parts(&self) -> Option<(&'static str, String)> {
        let parts = match self {
            OxyError::ConfigurationError(m) => ("configuration", m),
            OxyError::ArgumentError(m) => ("argument", m),
            OxyError::RuntimeError(m) => ("runtime", m),
            OxyError::SerializerError(m) => ("serializer", m),
            OxyError::SecretManager(m) => ("secret_manager", m),
            OxyError::SecretNotFound(Some(var)) => ("secret_not_found", var),
            OxyError::IOError(m) => ("io", m),
            OxyError::DBError(m) => ("db_error", m),
            OxyError::Database(m) => ("database", m),
            _ => return None,
        };
        Some((parts.0, parts.1.clone()))
    }
}

impl From<Box<dyn std::error::Error>> for OxyError {
    fn from(error: Box<dyn std::error::Error>) -> Self {
        OxyError::RuntimeError(error.to_string())
    }
}

impl From<anyhow::Error> for OxyError {
    fn from(error: anyhow::Error) -> Self {
        OxyError::RuntimeError(error.to_string())
    }
}

impl From<String> for OxyError {
    fn from(error: String) -> Self {
        OxyError::RuntimeError(error)
    }
}

impl<T> From<PoisonError<T>> for OxyError {
    fn from(error: PoisonError<T>) -> Self {
        OxyError::RuntimeError(format!("Failed to acquire lock: {error}"))
    }
}

impl<T> From<TryLockError<T>> for OxyError {
    fn from(error: TryLockError<T>) -> Self {
        OxyError::RuntimeError(format!("Failed to acquire lock: {error}"))
    }
}

impl From<serde_json::Error> for OxyError {
    fn from(error: serde_json::Error) -> Self {
        OxyError::SerializerError(error.to_string())
    }
}

impl<Event> From<SendError<Event>> for OxyError {
    fn from(error: SendError<Event>) -> Self {
        OxyError::RuntimeError(format!("Failed to send event: {error}"))
    }
}

impl From<JoinError> for OxyError {
    fn from(error: JoinError) -> Self {
        OxyError::RuntimeError(format!("Failed to join task: {error}"))
    }
}

impl From<std::io::Error> for OxyError {
    fn from(error: std::io::Error) -> Self {
        OxyError::IOError(error.to_string())
    }
}

/// Log this error as it leaves a handler, and report it to Sentry only when it
/// is **ours**.
///
/// An authentication failure is the CALLER's credential, so it is not reported.
/// The issue it filed was unactionable by construction — the fix is always
/// "present a credential that admits" — and every junk token was one more event
/// against the quota. It also looked new every release: nothing pins the
/// fingerprint of an exception event (see `report_to_sentry`), which keeps the
/// stack `attach_stacktrace` gives it at send time, and
/// `oxy_telemetry::sentry_config::normalize_tracing_event` deliberately leaves an event
/// carrying an exception alone.
///
/// `/external/api` has always avoided this: its refusal answers through
/// `oxy_authn::middleware::unauthorized`, which never comes through here, so a
/// `CORS: *` surface cannot be used to fill the quota. `/api` is the same
/// refusal on a surface with less traffic, and had no reason to be louder.
///
/// Still logged, once, at `warn`: a 401 the caller asked for is not an
/// incident, and the detail belongs in the platform logs where the caller can
/// be identified. Deliberately the ONLY line — `auth_middleware` has no log of
/// its own, because the two together said the same thing twice.
///
/// A free function rather than a method, and not an `if` inside the conversion
/// below, because the metrics gate holds both shapes still: that conversion is
/// one exhaustive match recorded at cyclomatic 27 against a limit of 15, and
/// `impl OxyError` is recorded at wmc 69 against 60. Growing either fails the
/// gate, and neither reads better for carrying this.
///
/// A fault files TWO Sentry events, as it did when the second was a direct
/// `sentry::capture_error`: the `Error occurred` line is an `error!`, so the
/// layer files it as a message issue grouped per call site, and
/// `report_to_sentry` files the exception issue with the chain. Pinned end to
/// end in `oxy_telemetry`'s `sentry_config_oxy_error_tests`.
fn log_on_the_way_out(error: &OxyError) {
    if matches!(error, OxyError::AuthenticationError(_)) {
        tracing::warn!("Authentication failed: {error}");
        return;
    }
    tracing::error!("Error occurred: {}", error);
    report_to_sentry(error);
}

/// The context a Sentry issue for `error` carries beyond its chain and
/// category: the tool call that failed, or the filter that was refused.
#[derive(Default)]
struct ReportFields<'a> {
    call_id: Option<&'a str>,
    handle: Option<&'a str>,
    param: Option<&'a str>,
    filter_name: Option<&'a str>,
    expected_type: Option<&'a str>,
    actual_type: Option<&'a str>,
    error_details: Option<&'a str>,
}

fn report_fields(error: &OxyError) -> ReportFields<'_> {
    match error {
        OxyError::ToolCallError {
            call_id,
            handle,
            param,
            ..
        } => ReportFields {
            call_id: Some(call_id),
            handle: Some(handle),
            param: Some(param),
            ..ReportFields::default()
        },
        OxyError::MissingRequiredFilter { filter } | OxyError::UnsupportedFilter { filter } => {
            ReportFields {
                filter_name: Some(filter),
                ..ReportFields::default()
            }
        }
        OxyError::InvalidFilterType {
            filter,
            expected,
            actual,
            details,
        } => ReportFields {
            filter_name: Some(filter),
            expected_type: Some(expected),
            actual_type: Some(actual),
            error_details: Some(details),
            ..ReportFields::default()
        },
        _ => ReportFields::default(),
    }
}

/// The `tracing` target of the event that files an `OxyError` as a Sentry
/// issue. It carries values no other sink had before (a tool call's `param`),
/// so it is for the Sentry issue path ONLY: `oxy-telemetry`'s
/// `sentry_disposition` makes it an issue with no breadcrumb and no Sentry Logs
/// copy, and every other sink's filter adds [`SENTRY_REPORT_OFF`].
pub const SENTRY_REPORT_TARGET: &str = "oxy_shared::errors::sentry_report";

/// The `EnvFilter` directive that keeps [`SENTRY_REPORT_TARGET`] out of a
/// non-Sentry sink (stderr, the log file, OTLP, product observability).
pub const SENTRY_REPORT_OFF: &str = "oxy_shared::errors::sentry_report=off";

/// File `error` as a Sentry issue, through `tracing` so this kernel crate
/// carries no Sentry SDK. `oxy-telemetry`'s Sentry layer turns it into the
/// event a direct `sentry::capture_error` produced:
///
/// - **Its own target**, [`SENTRY_REPORT_TARGET`], so it reaches the Sentry
///   issue path and nothing else. What the other sinks see is unchanged: the
///   `Error occurred` line in `log_on_the_way_out`.
/// - **No message, on purpose.** The `error` field becomes the exception chain
///   (sentry-tracing's `record_error`). A message beside it would make
///   sentry-tracing wrap the chain in a synthetic exception, retitling and
///   regrouping every issue.
/// - `tags.error_category` becomes the `error_category` tag.
/// - Always at `error!`, because only `error` is an event. `oxy.sentry_level`
///   carries [`OxyError::sentry_level`], and `oxy-telemetry`'s `before_send`
///   files the issue at that level and drops the field. The field name is a
///   contract with that callback, pinned end to end by `oxy_telemetry`'s
///   `sentry_config_oxy_error_tests`.
/// - The rest are the extras the direct capture set on the scope; they arrive
///   in the event's "Rust Tracing Fields" context.
fn report_to_sentry(error: &OxyError) {
    let fields = report_fields(error);
    let level = if error.sentry_level() == tracing::Level::WARN {
        "warning"
    } else {
        "error"
    };
    tracing::error!(
        target: SENTRY_REPORT_TARGET,
        error = error as &(dyn std::error::Error + 'static),
        tags.error_category = error.category(),
        oxy.sentry_level = level,
        call_id = fields.call_id,
        handle = fields.handle,
        param = fields.param,
        filter_name = fields.filter_name,
        expected_type = fields.expected_type,
        actual_type = fields.actual_type,
        error_details = fields.error_details,
    );
}

impl From<OxyError> for StatusCode {
    fn from(error: OxyError) -> Self {
        log_on_the_way_out(&error);

        match error {
            OxyError::ConfigurationError(_) => StatusCode::BAD_REQUEST,
            OxyError::ArgumentError(_) => StatusCode::BAD_REQUEST,
            OxyError::RuntimeError(_) => StatusCode::INTERNAL_SERVER_ERROR,
            OxyError::LLMError(_) => StatusCode::INTERNAL_SERVER_ERROR,
            OxyError::AgentError(_) => StatusCode::INTERNAL_SERVER_ERROR,
            OxyError::AnonymizerError(_) => StatusCode::INTERNAL_SERVER_ERROR,
            OxyError::SerializerError(_) => StatusCode::INTERNAL_SERVER_ERROR,
            OxyError::IOError(_) => StatusCode::INTERNAL_SERVER_ERROR,
            OxyError::DBError(_) => StatusCode::INTERNAL_SERVER_ERROR,
            OxyError::DatabaseUnreachable(_) => StatusCode::INTERNAL_SERVER_ERROR,
            OxyError::AtCapacity(_) => StatusCode::SERVICE_UNAVAILABLE,
            OxyError::Database(_) => StatusCode::INTERNAL_SERVER_ERROR,
            OxyError::SecretManager(_) => StatusCode::INTERNAL_SERVER_ERROR,
            OxyError::SecretNotFound(_) => StatusCode::INTERNAL_SERVER_ERROR,
            OxyError::AuthenticationError(_) => StatusCode::UNAUTHORIZED,
            OxyError::AuthorizationError(_) => StatusCode::FORBIDDEN,
            OxyError::ValidationError(_) => StatusCode::BAD_REQUEST,
            OxyError::MissingRequiredFilter { .. } => StatusCode::BAD_REQUEST,
            OxyError::UnsupportedFilter { .. } => StatusCode::BAD_REQUEST,
            OxyError::InvalidFilterType { .. } => StatusCode::BAD_REQUEST,
            OxyError::FilterSizeLimitExceeded { .. } => StatusCode::BAD_REQUEST,
            OxyError::CryptographyError(_) => StatusCode::INTERNAL_SERVER_ERROR,
            OxyError::InitializationError(_) => StatusCode::INTERNAL_SERVER_ERROR,
            OxyError::JobError(_) => StatusCode::INTERNAL_SERVER_ERROR,
            OxyError::ToolCallError { .. } => StatusCode::INTERNAL_SERVER_ERROR,
            OxyError::SemanticLayerError(_semantic_layer_error) => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        }
    }
}

#[cfg(test)]
#[path = "errors_tests.rs"]
mod tests;
