use thiserror::Error;

#[derive(Debug, Error)]
pub enum AirhouseError {
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("resource already exists: {0}")]
    AlreadyExists(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("rate limited: {0}")]
    RateLimited(String),
    #[error("provisioning failed: {0}")]
    Provisioning(String),
    /// The request failed on the way, or the host's circuit breaker refused it
    /// (`oxy_http::SendGuarded`) because Airhouse stopped answering.
    #[error("transport error: {0}")]
    Transport(#[from] oxy_http::SendError),
}

/// A failure reading a response the host did send (`resp.json()`,
/// `resp.text()`), which never went through the breaker.
impl From<reqwest::Error> for AirhouseError {
    fn from(e: reqwest::Error) -> Self {
        AirhouseError::Transport(e.into())
    }
}
