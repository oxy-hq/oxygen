use super::OxyError;
use ::http::StatusCode;

/// An LLM provider error reaches `OxyError` as one of the two variants the
/// removed `From<async_openai::error::OpenAIError>` produced: `LLMError` for a
/// context-window overflow, `RuntimeError` for everything else. Moving that
/// conversion out of the kernel must not move either one's status, Sentry
/// category or Sentry level.
#[test]
fn llm_provider_errors_keep_their_status_category_and_level() {
    let cases = [
        (
            OxyError::LLMError(
                "Context window length exceeded. Shorten the prompt being sent to the LLM.".into(),
            ),
            "llm",
        ),
        (
            OxyError::RuntimeError("Error in completion request: ApiError(..)".into()),
            "runtime",
        ),
    ];
    for (error, category) in cases {
        assert_eq!(error.category(), category);
        assert_eq!(error.sentry_level(), tracing::Level::ERROR);
        assert_eq!(
            StatusCode::from(error),
            StatusCode::INTERNAL_SERVER_ERROR,
            "{category}"
        );
    }
}

/// Each code in `from_kind`'s table rebuilds the one variant whose
/// `category()` it is, so the code survives the round trip.
#[test]
fn from_kind_rebuilds_the_variant_its_code_names() {
    for code in [
        "configuration",
        "argument",
        "runtime",
        "serializer",
        "secret_manager",
        "secret_not_found",
        "io",
    ] {
        assert!(super::is_known_kind(code), "{code}");
        assert_eq!(OxyError::from_kind(code, "m".into()).category(), code);
    }
}

/// `DBError` and `Database` share the category `database`, so each travels
/// under a seam code of its own and comes back as itself, still reporting
/// `database` (domain V3-d5).
#[test]
fn the_two_database_variants_keep_apart_through_their_seam_codes() {
    let db_error = OxyError::from_kind("db_error", "m".into());
    let database = OxyError::from_kind("database", "m".into());
    assert!(
        matches!(&db_error, OxyError::DBError(m) if m == "m"),
        "{db_error:?}"
    );
    assert!(
        matches!(&database, OxyError::Database(m) if m == "m"),
        "{database:?}"
    );
    assert_eq!(db_error.category(), "database");
    assert_eq!(database.category(), "database");
}

/// `kind_parts` is `from_kind`'s inverse on every variant in the table, and
/// `None` on any other.
#[test]
fn kind_parts_inverts_from_kind() {
    for code in [
        "configuration",
        "argument",
        "runtime",
        "serializer",
        "secret_manager",
        "secret_not_found",
        "io",
        "db_error",
        "database",
    ] {
        let error = OxyError::from_kind(code, "payload".into());
        assert_eq!(
            error.kind_parts(),
            Some((code, "payload".to_string())),
            "{code}"
        );
    }
    assert_eq!(OxyError::SecretNotFound(None).kind_parts(), None);
    assert_eq!(OxyError::LLMError("m".into()).kind_parts(), None);
    assert_eq!(OxyError::DatabaseUnreachable("m".into()).kind_parts(), None);
}

/// An unknown code is a bug in the lower crate's `kind()`: it answers as a
/// runtime error with the message kept, never dropped.
#[test]
fn from_kind_answers_an_unknown_code_as_a_runtime_error() {
    assert!(!super::is_known_kind("filter_validation"));
    let error = OxyError::from_kind("no_such_kind", "kept".into());
    assert!(
        matches!(&error, OxyError::RuntimeError(m) if m == "kept"),
        "{error:?}"
    );
}

/// A refusal for capacity is "retry later", so it answers 503 and files a
/// warning, not an error: the request was fine and the backend was full.
#[test]
fn at_capacity_is_a_retryable_503() {
    let error = OxyError::AtCapacity("full".into());
    assert_eq!(error.category(), "at_capacity");
    assert_eq!(error.sentry_level(), tracing::Level::WARN);
    assert_eq!(StatusCode::from(error), StatusCode::SERVICE_UNAVAILABLE);
}
