//! The kind-code seam between `oxy_config::ConfigError` and
//! `oxy_shared::errors::OxyError`, pinned exhaustively (domain V3-d2). Here
//! because `oxy` sits above both kernel crates, and neither may name the other.
//!
//! The contract: a caller that used to get `OxyError::X(payload)` from
//! oxy-config now gets a `ConfigError` and writes
//! `OxyError::from_kind(e.kind(), e.to_string())`. That must give back the very
//! `OxyError` the code built before: same variant and payload (so every `match`
//! on it still takes the same arm), same `Display`, same Sentry category and
//! level, same HTTP status.

use http::StatusCode;
use oxy_config::ConfigError;
use oxy_shared::errors::{OxyError, is_known_kind};

/// The `OxyError` each `ConfigError` stands for: what oxy-config constructed
/// before it had an error of its own. Exhaustive on purpose, with no wildcard:
/// a new `ConfigError` variant fails to compile here until its pre-seam
/// `OxyError` is written down, and then belongs in [`samples`] too.
fn before(error: &ConfigError) -> OxyError {
    match error.clone() {
        ConfigError::Configuration(m) => OxyError::ConfigurationError(m),
        ConfigError::Argument(m) => OxyError::ArgumentError(m),
        ConfigError::Runtime(m) => OxyError::RuntimeError(m),
        ConfigError::Serializer(m) => OxyError::SerializerError(m),
        ConfigError::SecretManager(m) => OxyError::SecretManager(m),
        ConfigError::SecretNotFound(var) => OxyError::SecretNotFound(Some(var)),
        // Domain V3-d5: what the secret stores and workspace adapters raise.
        ConfigError::Io(m) => OxyError::IOError(m),
        ConfigError::DbError(m) => OxyError::DBError(m),
        ConfigError::Database(m) => OxyError::Database(m),
    }
}

/// Payloads that could trip a `to_string()` round trip: empty, multi-line,
/// non-ASCII, and text that looks like another variant's `Display`.
const PAYLOADS: &[&str] = &[
    "",
    "Invalid configuration: models[0].api_url: required",
    "line one\nline two",
    "naïve — ünïcode ✓",
    "Some(\"NESTED\")",
    "{0}",
];

/// One of every variant, with each payload.
fn samples() -> Vec<ConfigError> {
    let variants: [fn(String) -> ConfigError; 9] = [
        ConfigError::Configuration,
        ConfigError::Argument,
        ConfigError::Runtime,
        ConfigError::Serializer,
        ConfigError::SecretManager,
        ConfigError::SecretNotFound,
        ConfigError::Io,
        ConfigError::DbError,
        ConfigError::Database,
    ];
    variants
        .iter()
        .flat_map(|variant| PAYLOADS.iter().map(|p| variant(p.to_string())))
        .collect()
}

fn round_trip(error: &ConfigError) -> OxyError {
    OxyError::from_kind(error.kind(), error.to_string())
}

#[test]
fn every_config_error_kind_is_in_the_from_kind_table() {
    for error in samples() {
        assert!(
            is_known_kind(error.kind()),
            "{:?}: kind {:?} would fall back to RuntimeError",
            error,
            error.kind()
        );
    }
}

#[test]
fn every_config_error_round_trips_to_the_oxy_error_it_replaced() {
    for error in samples() {
        let got = round_trip(&error);
        let want = before(&error);
        // Debug pins the variant and its payload: what every `match` reads.
        assert_eq!(format!("{got:?}"), format!("{want:?}"), "{error:?}");
        assert_eq!(got.to_string(), want.to_string(), "{error:?}: Display");
        assert_eq!(got.category(), want.category(), "{error:?}: category");
        // kind() is the category, or the seam code where two variants share
        // one (`db_error`, `database`); `kind_parts` is the same code.
        assert_eq!(
            want.kind_parts(),
            Some((error.kind(), error.to_string())),
            "{error:?}: kind()"
        );
        assert_eq!(got.sentry_level(), want.sentry_level(), "{error:?}: level");
        assert_eq!(
            StatusCode::from(got),
            StatusCode::from(want),
            "{error:?}: status"
        );
    }
}

/// The variants span both statuses and both levels, so a table entry
/// pointing at the wrong variant cannot pass by sharing them.
#[test]
fn the_round_trip_keeps_each_variants_status_and_level() {
    let cases = [
        (
            ConfigError::Configuration("c".into()),
            StatusCode::BAD_REQUEST,
            tracing::Level::WARN,
        ),
        (
            ConfigError::Argument("a".into()),
            StatusCode::BAD_REQUEST,
            tracing::Level::WARN,
        ),
        (
            ConfigError::Runtime("r".into()),
            StatusCode::INTERNAL_SERVER_ERROR,
            tracing::Level::ERROR,
        ),
        (
            ConfigError::Serializer("s".into()),
            StatusCode::INTERNAL_SERVER_ERROR,
            tracing::Level::ERROR,
        ),
        (
            ConfigError::SecretManager("m".into()),
            StatusCode::INTERNAL_SERVER_ERROR,
            tracing::Level::ERROR,
        ),
        (
            ConfigError::SecretNotFound("V".into()),
            StatusCode::INTERNAL_SERVER_ERROR,
            tracing::Level::WARN,
        ),
        (
            ConfigError::Io("i".into()),
            StatusCode::INTERNAL_SERVER_ERROR,
            tracing::Level::ERROR,
        ),
        (
            ConfigError::DbError("d".into()),
            StatusCode::INTERNAL_SERVER_ERROR,
            tracing::Level::ERROR,
        ),
        (
            ConfigError::Database("d".into()),
            StatusCode::INTERNAL_SERVER_ERROR,
            tracing::Level::ERROR,
        ),
    ];
    for (error, status, level) in cases {
        let got = round_trip(&error);
        assert_eq!(got.sentry_level(), level, "{error:?}");
        assert_eq!(StatusCode::from(got), status, "{error:?}");
    }
}

/// `SecretNotFound` is the one variant whose `OxyError` payload is not its
/// `Display`: the variable name comes back inside `Some`, where
/// `oxy-workspace-runtime`'s connector reads it (`var.as_deref()`).
#[test]
fn a_missing_secret_comes_back_with_its_variable_name() {
    let got = round_trip(&ConfigError::SecretNotFound("SNOWFLAKE_KEY".into()));
    assert!(
        matches!(&got, OxyError::SecretNotFound(Some(var)) if var == "SNOWFLAKE_KEY"),
        "{got:?}"
    );
    assert_eq!(got.to_string(), "Some(\"SNOWFLAKE_KEY\")");
}

/// The other direction, for an adapter implementing one of oxy-config's ports
/// in `OxyError` (the secret stores, `oxy_platform::secrets::config_error`):
/// every `OxyError` in the seam goes down to a `ConfigError` and comes back as
/// itself, with the same `Debug`, `Display`, category, level and status.
#[test]
fn every_seam_oxy_error_survives_the_trip_down_and_back() {
    for error in samples() {
        let original = before(&error);
        let (kind, payload) = original.kind_parts().expect("in the seam");
        let down = ConfigError::from_kind(kind, payload).expect("a ConfigError kind");
        assert_eq!(down, error, "{original:?}: down");
        let back = round_trip(&down);
        assert_eq!(format!("{back:?}"), format!("{original:?}"));
        assert_eq!(back.to_string(), original.to_string());
        assert_eq!(back.category(), original.category());
        assert_eq!(back.sentry_level(), original.sentry_level());
        assert_eq!(StatusCode::from(back), StatusCode::from(original));
    }
}

/// `DBError` and `Database` share the category `database`; through their
/// seam codes each comes back as itself, and both still report `database`.
#[test]
fn the_two_database_variants_stay_apart_and_both_report_database() {
    let db_error = round_trip(&ConfigError::DbError("x".into()));
    let database = round_trip(&ConfigError::Database("x".into()));
    assert!(matches!(db_error, OxyError::DBError(_)), "{db_error:?}");
    assert!(matches!(database, OxyError::Database(_)), "{database:?}");
    assert_eq!(db_error.category(), "database");
    assert_eq!(database.category(), "database");
}
