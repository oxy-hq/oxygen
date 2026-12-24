/// Errors returned by `agentic_llm::LlmClient` and [`LlmProvider`] calls.
#[derive(Debug)]
pub enum LlmError {
    /// HTTP transport or server error.
    Http(String),
    /// Transient transport failure (connection error, timeout, or HTTP 5xx).
    /// Distinct from [`LlmError::Http`] because retrying after a backoff delay
    /// may succeed; the engine retries this on the same bounded-backoff path as
    /// [`LlmError::RateLimit`].
    Transient(String),
    /// Authentication failure (bad or missing API key).
    Auth(String),
    /// Rate limit exceeded (HTTP 429). Retrying after a backoff delay may
    /// succeed. `retry_after` carries the provider's `Retry-After` hint
    /// (delta-seconds form) when present, so the engine can honor the
    /// provider's requested delay instead of a blind exponential backoff.
    RateLimit {
        message: String,
        retry_after: Option<std::time::Duration>,
    },
    /// Response could not be parsed.
    Parse(String),
    /// The model produced thinking/reasoning but no text output — likely
    /// hit `max_tokens` during the thinking phase.
    EmptyResponse { reason: String },
    /// The call gate did not admit the call ([`super::LlmCallGate::admit`]):
    /// no request was sent to the provider.
    Refused(super::LlmRefusal),
}

impl std::fmt::Display for LlmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LlmError::Http(msg) => write!(f, "HTTP error: {msg}"),
            LlmError::Transient(msg) => write!(f, "transient error: {msg}"),
            LlmError::Auth(msg) => write!(f, "auth error: {msg}"),
            LlmError::RateLimit { message, .. } => {
                write!(f, "rate limit exceeded: {message}")
            }
            LlmError::Parse(msg) => write!(f, "parse error: {msg}"),
            LlmError::EmptyResponse { reason } => {
                write!(f, "empty response from model: {reason}")
            }
            LlmError::Refused(refusal) => write!(f, "model call refused: {refusal}"),
        }
    }
}

impl std::error::Error for LlmError {}
