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
