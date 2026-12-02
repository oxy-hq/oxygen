//! The errors a pipeline start and a headless run report, and the clarifying
//! question prefix. Out of `agentic_pipeline` (depth agentic-4, A2), which
//! re-exports them at their old paths. They name no domain type.

#[derive(Debug)]
pub enum PipelineError {
    Config(String),
    Build(String),
    Db(sea_orm::DbErr),
    /// Something the run needs could not be read right now — the workspace is
    /// not compiled yet, or the compile boundary did not answer. The one
    /// variant a caller should retry rather than report as the request's
    /// fault. See [`PipelineError::is_retryable`].
    Unavailable(String),
}

impl PipelineError {
    /// Whether the same request can succeed later with nothing changed by the
    /// caller. Callers answering over HTTP map this to `503`, not `400`.
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Unavailable(_))
    }
}

impl std::fmt::Display for PipelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Config(msg) => write!(f, "config error: {msg}"),
            Self::Build(msg) => write!(f, "build error: {msg}"),
            Self::Db(e) => write!(f, "db error: {e}"),
            Self::Unavailable(msg) => write!(f, "temporarily unavailable, retry: {msg}"),
        }
    }
}

impl From<sea_orm::DbErr> for PipelineError {
    fn from(e: sea_orm::DbErr) -> Self {
        Self::Db(e)
    }
}

impl std::error::Error for PipelineError {}

/// Error from `agentic_pipeline::PipelineBuilder::start`, carrying the persisted `run_id`
/// when one was created before the failure.
///
/// On a fast failure (e.g. a broken semantics file) the run row is still
/// inserted and marked `failed`, so it appears in the thread's run history.
/// Callers (the HTTP layer) need that id to de-duplicate the live failed
/// state against the persisted run — without it the frontend renders the
/// user message and error twice.
#[derive(Debug)]
pub struct PipelineStartError {
    /// `Some` when a run row was inserted (and marked failed) before the
    /// error; `None` when the failure happened before any row existed
    /// (e.g. config not found) or for delegation children.
    pub run_id: Option<String>,
    pub source: PipelineError,
}

impl std::fmt::Display for PipelineStartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Delegate to the source so existing `format!("{e}")` callers are
        // unaffected by the wrapper.
        write!(f, "{}", self.source)
    }
}

impl std::error::Error for PipelineStartError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

impl From<PipelineError> for PipelineStartError {
    fn from(source: PipelineError) -> Self {
        Self {
            run_id: None,
            source,
        }
    }
}

/// How a headless run's error text starts when the run stopped on a
/// clarifying question (either runtime); the question follows it. The eval
/// harness reads it to grade a run that asked rather than answered.
pub const CLARIFYING_QUESTION_PREFIX: &str = "agentic pipeline asked a clarifying question: ";

/// Why a headless run produced no answer, split where its callers need it: an
/// agent that could not be read is a run that never started; anything after
/// that is the agent failing.
#[derive(Debug)]
pub enum HeadlessError {
    /// The agent's definition or its context documents could not be read —
    /// not compiled into the revision yet, no such agent, a ref outside the
    /// workspace. The run never had an agent to start.
    Load(String),
    /// A definition was found and does not parse. The agent is broken, the
    /// same as one that loads and then fails.
    Invalid(String),
    /// The definition loaded and the run failed: no model or key, no
    /// connector, a clarifying question, an LLM or query error.
    Run(String),
}

impl std::fmt::Display for HeadlessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load(msg) | Self::Invalid(msg) | Self::Run(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for HeadlessError {}
