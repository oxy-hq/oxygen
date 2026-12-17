//! [`IsolationError`]: why an acquire, attach, exec, file operation or release
//! did not happen.

use std::fmt;

/// Every failure a backend reports, in terms a caller can act on.
///
/// There is no variant that means "ran it somewhere else instead": a caller
/// that gets an error does not run the work, and nothing in this port falls
/// back to the caller's own process.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IsolationError {
    /// This process has no isolation backend. Not retryable here; another
    /// node may have one.
    #[error("no isolation backend is configured on this process")]
    NotConfigured,
    /// The backend will not do what was asked: see [`Refusal::what`]. Not
    /// retryable: the same request fails the same way.
    #[error("isolation request refused: {0}")]
    Unsupported(Refusal),
    /// No environment could be had in time (an empty warm pool, a provider's
    /// rate limit). Retryable.
    #[error("no isolated environment available: {0}")]
    Capacity(String),
    /// The environment is gone: released, idle past its timeout, past its TTL,
    /// lost with its host, or never this owner's to attach.
    #[error("the isolated environment is gone: {0}")]
    Gone(String),
    /// A file or directory a file operation named does not exist.
    #[error("no such file or directory in the isolated environment: {0}")]
    NotFound(String),
    /// Anything else the backend reports (its API unreachable, a malformed
    /// answer). Retryable.
    #[error("isolation backend failed: {0}")]
    Backend(String),
}

/// Why a request was refused, typed so a caller can tell an intent the
/// backend cannot hold from a request it got wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub what: Refused,
    pub detail: String,
}

/// What was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Refused {
    /// The request or command is malformed, or a path is outside scratch.
    Request,
    /// A stronger [`crate::Level`] than the backend has.
    Level,
    /// A network intent the backend cannot enforce (a hosted sandbox with no
    /// `public_only`, a runtime with no allow-list).
    Network,
    /// More CPU, memory or scratch than the profile gives.
    Resources,
    /// A TTL or idle timeout the backend cannot keep.
    Ttl,
    /// A profile the backend has no mapping for.
    Profile,
    /// A [`crate::Capabilities`] the backend lacks.
    Capability,
    /// Over a size cap (a file past [`crate::MAX_FILE_BYTES`] or past what the
    /// caller would take).
    Limit,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.what, self.detail)
    }
}

impl IsolationError {
    /// A refusal of kind `what`.
    pub fn refused(what: Refused, detail: impl Into<String>) -> Self {
        IsolationError::Unsupported(Refusal {
            what,
            detail: detail.into(),
        })
    }

    /// Whether trying the same thing again later may work.
    pub fn retryable(&self) -> bool {
        matches!(
            self,
            IsolationError::Capacity(_) | IsolationError::Backend(_)
        )
    }

    /// The refusal's kind, when this is one.
    pub fn refusal(&self) -> Option<Refused> {
        match self {
            IsolationError::Unsupported(r) => Some(r.what),
            _ => None,
        }
    }
}
