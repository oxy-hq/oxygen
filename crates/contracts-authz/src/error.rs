//! The port's one failure: the facts behind an answer could not be read.

/// Why an enforcement read has no answer. Kept apart from "no": a caller that
/// must not read a failed lookup as a refusal (a queued send's delivery, say)
/// tells the two apart by this `Err`.
#[derive(Debug, thiserror::Error)]
pub enum AuthzError {
    /// The platform database could not answer: it could not be opened, or a
    /// read failed. Carries the database's message. Since domain T0-c1 the
    /// enforcer opens its own connection, so the port names no database type
    /// (it carried the `sea_orm::DbErr` until then).
    #[error("the platform database could not answer: {0}")]
    Unavailable(String),
}
