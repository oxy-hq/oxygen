//! The two airway resets, as a transport names them: what to rewind, what was
//! rewound, and why either refused.
//!
//! [`ResetSchemaError`] holds only text, so it moved here from
//! `agentic_pipeline::executor` (depth agentic-4, B1), which re-exports it.
//! The cursor reset's own types are the airway domain's
//! (`agentic_airway::reset::{CursorScope, ClearedCursors, CursorResetRefusal}`)
//! and `agentic_pipeline::executor::ResetCursorsError` carries the last of them,
//! so this module **mirrors** them field for field. `agentic-pipeline`'s
//! `drivers` maps the domain's values into these, and its `drivers_port` test
//! checks every mirrored `Display` against the original.

/// Error from `agentic_pipeline::executor::PipelineTaskExecutor::reset_airway_schema`,
/// split so the transport maps a caller mistake to `400` and a server-side
/// failure to `500` (a failed destination drop or state delete is not a client
/// error).
#[derive(Debug)]
pub enum ResetSchemaError {
    /// Bad/unknown `pipeline_ref`, an unparseable spec, or a non-airhouse
    /// destination — the caller's input. → `400`.
    BadRequest(String),
    /// State read/delete or the destination drop failed — server-side. → `500`.
    Internal(String),
    /// The pipeline's YAML could not be resolved **on this node** — a
    /// compile-boundary blip, or a revision still compiling. → `503`.
    ///
    /// Not `BadRequest`: the caller's `pipeline_ref` may be perfectly good, and
    /// telling them it is bad is both false and unactionable. Same reasoning as
    /// `AirwayRunError::Unavailable` on the start path — this variant exists so
    /// the two paths do not disagree about the same condition inside one file.
    Unavailable(String),
    /// The promoted revision does not serve this ref and this node holds no
    /// working copy. → `503`, like [`Unavailable`](Self::Unavailable), and kept
    /// apart for the reason `AirwayRunError::NotInRevision` gives: a compile is
    /// what fixes it, and the transport has to be able to say so.
    NotInRevision(String),
}

impl std::fmt::Display for ResetSchemaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadRequest(m)
            | Self::Internal(m)
            | Self::Unavailable(m)
            | Self::NotInRevision(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for ResetSchemaError {}

/// Which cursors a reset rewinds: `agentic_airway::reset::CursorScope`, mirrored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CursorScope {
    /// Every resource holding a cursor in this pipeline's state.
    AllResources,
    /// Named resources only, by their **raw** names.
    Resources(Vec<String>),
}

/// What a cursor reset did: `agentic_airway::reset::ClearedCursors`, mirrored.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClearedCursors {
    /// Resources whose cursor was removed, sorted.
    pub cleared: Vec<String>,
    /// Resources the caller named that held no cursor.
    pub not_held: Vec<String>,
}

/// One reason the convergence judgement refused a cursor reset:
/// `agentic_airway::reset::CursorResetRefusal`, as a transport answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorRefusal {
    /// The refusal's stable machine code (`CursorResetRefusal::kind`):
    /// `would_duplicate` or `unknown_ownership`.
    pub kind: &'static str,
    /// The table the reason is about (`CursorResetRefusal::table`).
    pub table: String,
    /// The reason, rendered (`CursorResetRefusal`'s `Display`).
    pub reason: String,
}

/// `agentic_pipeline::executor::ResetCursorsError`, mirrored: the same variants
/// and the same `Display`, with each refusal carried as a [`CursorRefusal`].
/// `/resource-cursors` (the cursor listing) answers with it too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResetCursorsError {
    /// Bad/unknown `pipeline_ref` or an unparseable spec. → `400`.
    BadRequest(String),
    /// The state read or the cursor write failed — server-side. → `500`.
    Internal(String),
    /// The pipeline's YAML could not be resolved **on this node**. → `503`.
    Unavailable(String),
    /// The promoted revision does not serve this ref and this node holds no
    /// working copy. → `503`, never `400`.
    NotInRevision(String),
    /// The convergence judgement refused, with every reason. → `409`.
    Refused(Vec<CursorRefusal>),
    /// Something else holds the pipeline's single-flight lease. → `409`, and
    /// not overridable by `force`. `run_id` is the lease holder, which may be
    /// another reset or the acquire's contention sentinel, not only a run, so
    /// `message` is pipeline's own rendering of who holds it.
    PipelineRunning { run_id: String, message: String },
}

impl std::fmt::Display for ResetCursorsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadRequest(m)
            | Self::Internal(m)
            | Self::Unavailable(m)
            | Self::NotInRevision(m) => f.write_str(m),
            Self::Refused(refusals) => {
                let reasons: Vec<&str> = refusals.iter().map(|r| r.reason.as_str()).collect();
                write!(f, "cursor reset refused: {}", reasons.join("; "))
            }
            Self::PipelineRunning { message, .. } => f.write_str(message),
        }
    }
}

impl std::error::Error for ResetCursorsError {}
