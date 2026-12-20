//! The engine's control-plane ports over Oxy's Postgres (design §10.2, §11.2): one production
//! implementation per port, named after it.
//!
//! The lease is the concurrency boundary between pods, so every ledger write is one statement
//! whose `WHERE` carries the lease check: the database resolves a race, never application
//! code reading first. Lease expiry is Postgres `now()`, one clock across pods; only
//! [`PostgresRunLedger`]'s `stamp` takes the engine's clock reading, because the stamp
//! contract orders run write times by it.

mod clock;
mod definitions;
mod effects;
mod ledger;
mod registry;

pub use clock::SystemClock;
pub use definitions::PostgresDefinitionStore;
pub use effects::PostgresEffectSink;
pub use ledger::{LEASE_SECS, PostgresRunLedger};
pub use registry::PostgresModelRegistry;

use oxy_airdynamic::ports::PortError;
use sea_orm::DbErr;

/// A database failure as the engine sees it, with no SQL text in it.
///
/// A data exception or an integrity-constraint violation (SQLSTATE class 22 or 23) is
/// `Refused`: the same write fails the same way on every retry. Everything else (a dropped
/// connection, an exhausted pool, a timeout) is `Unavailable`, which the run retries.
pub(crate) fn db_error(what: &str, e: DbErr) -> PortError {
    let code = sqlstate(&e);
    tracing::warn!(error = %e, sqlstate = ?code, "airdynamic control plane: {what}");
    match code {
        Some(c) if is_permanent(&c) => {
            PortError::Refused(format!("{what}: refused (SQLSTATE {c})"))
        }
        _ => PortError::Unavailable(format!("{what}: database unavailable")),
    }
}

/// The Postgres SQLSTATE an error carries, when it came from the server.
fn sqlstate(e: &DbErr) -> Option<String> {
    use sea_orm::RuntimeErr;
    let sqlx_err = match e {
        DbErr::Query(RuntimeErr::SqlxError(e))
        | DbErr::Exec(RuntimeErr::SqlxError(e))
        | DbErr::Conn(RuntimeErr::SqlxError(e)) => e,
        _ => return None,
    };
    let code = sqlx_err.as_database_error()?.code()?;
    Some(code.into_owned())
}

/// Class 22 (data exception) and class 23 (integrity constraint violation) never clear on retry.
fn is_permanent(sqlstate: &str) -> bool {
    sqlstate.starts_with("22") || sqlstate.starts_with("23")
}

/// A stored 32-char hex hash as its 16 bytes; `None` when malformed.
fn hash16(hex_text: &str) -> Option<[u8; 16]> {
    let bytes = hex::decode(hex_text).ok()?;
    bytes.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::{db_error, is_permanent};
    use oxy_airdynamic::ports::PortError;
    use sea_orm::DbErr;

    #[test]
    fn data_and_constraint_classes_are_permanent() {
        for code in ["23505", "23502", "23503", "22001", "22P02"] {
            assert!(is_permanent(code), "{code}");
        }
        for code in ["08006", "40001", "53300", "57014", "42P01"] {
            assert!(!is_permanent(code), "{code}");
        }
    }

    #[test]
    fn an_error_with_no_sqlstate_is_unavailable() {
        let e = DbErr::Custom("pool closed".into());
        assert!(matches!(db_error("x", e), PortError::Unavailable(_)));
    }
}
