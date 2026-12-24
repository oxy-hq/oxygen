//! The status a staff console delete answers when the database refuses it.

use axum::http::StatusCode;
use sea_orm::{DbErr, RuntimeErr};

/// `foreign_key_violation`: a `NO ACTION` foreign key, and every foreign key
/// before PostgreSQL 18.
const FOREIGN_KEY_VIOLATION: &str = "23503";
/// `restrict_violation`: an `ON DELETE RESTRICT` foreign key since PostgreSQL 18.
const RESTRICT_VIOLATION: &str = "23001";

/// Map a DbErr from a destructive admin operation (DELETE) to a StatusCode.
/// Only a refusal because other rows still reference this one yields 409, so
/// the operator knows to clean those up first. Every other error (connection
/// failures, internal SQL bugs, type errors) is a 500, so we don't lie about
/// the cause.
///
/// Reads the SQLSTATE itself: sea-orm's `SqlErr` knows 23503 and not 23001.
pub(super) fn map_destructive_db_err(e: DbErr) -> StatusCode {
    if let DbErr::Exec(RuntimeErr::SqlxError(err)) | DbErr::Query(RuntimeErr::SqlxError(err)) = &e
        && let Some(db_err) = err.as_database_error()
        && matches!(
            db_err.code().as_deref(),
            Some(FOREIGN_KEY_VIOLATION | RESTRICT_VIOLATION)
        )
    {
        tracing::warn!(
            "destructive admin op blocked by a constraint: {}",
            db_err.message()
        );
        return StatusCode::CONFLICT;
    }
    tracing::error!("destructive admin op failed: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}

#[cfg(test)]
mod tests {
    use super::*;
    use sea_orm::sqlx::error::{DatabaseError, ErrorKind};
    use std::borrow::Cow;
    use std::sync::Arc;

    /// A server error carrying only a SQLSTATE.
    #[derive(Debug)]
    struct ServerError(&'static str);

    impl std::fmt::Display for ServerError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "SQLSTATE {}", self.0)
        }
    }

    impl std::error::Error for ServerError {}

    impl DatabaseError for ServerError {
        fn message(&self) -> &str {
            "refused"
        }
        fn code(&self) -> Option<Cow<'_, str>> {
            Some(self.0.into())
        }
        fn as_error(&self) -> &(dyn std::error::Error + Send + Sync + 'static) {
            self
        }
        fn as_error_mut(&mut self) -> &mut (dyn std::error::Error + Send + Sync + 'static) {
            self
        }
        fn into_error(self: Box<Self>) -> Box<dyn std::error::Error + Send + Sync + 'static> {
            self
        }
        fn kind(&self) -> ErrorKind {
            ErrorKind::Other
        }
    }

    fn status(code: &'static str) -> [StatusCode; 2] {
        let err = || {
            let e = sea_orm::sqlx::Error::Database(Box::new(ServerError(code)));
            RuntimeErr::SqlxError(Arc::new(e))
        };
        [
            map_destructive_db_err(DbErr::Exec(err())),
            map_destructive_db_err(DbErr::Query(err())),
        ]
    }

    #[test]
    fn a_foreign_key_violation_is_a_conflict() {
        assert_eq!(status("23503"), [StatusCode::CONFLICT; 2]);
    }

    /// PostgreSQL 18 reports `ON DELETE RESTRICT` with its own SQLSTATE.
    #[test]
    fn a_restrict_violation_is_a_conflict() {
        assert_eq!(status("23001"), [StatusCode::CONFLICT; 2]);
    }

    #[test]
    fn any_other_error_is_a_server_error() {
        assert_eq!(status("23505"), [StatusCode::INTERNAL_SERVER_ERROR; 2]);
        assert_eq!(
            map_destructive_db_err(DbErr::Custom("pool closed".into())),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }
}
