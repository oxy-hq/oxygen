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
    ] {
        assert!(super::is_known_kind(code), "{code}");
        assert_eq!(OxyError::from_kind(code, "m".into()).category(), code);
    }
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
