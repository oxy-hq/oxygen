//! The platform database every guard here reads its facts from, handed in by
//! the host as [`PlatformDatabase`] rather than opened through
//! `oxy_platform::db::establish_connection` (domain phase, wave D, S4).
//!
//! The loader already takes the `DatabaseConnection` it reads through. What
//! opened one was each guard, middleware and extractor at the top of a request,
//! and those now take the port as a required value:
//!
//! - an extractor (`FromRequestParts<S>`) from router state, through
//!   `PlatformDatabase: FromRef<S>` (`oxy_server::app_state::AppState::platform_db`);
//! - a middleware from the state `from_fn_with_state` mounts it with.
//!
//! So a guard cannot run without one: a router that does not hand it the port
//! does not compile. A *failed* connect is still possible (the database is
//! down), and each caller decides what that costs, as it always did.
//!
//! The port is the kernel's [`entity::platform_db::PlatformDb`]; the one
//! production implementation is `oxy_platform::ProcessPlatformDb`, whose
//! `connect` is the process pool.

use std::sync::Arc;

use entity::platform_db::PlatformDb;
use oxy_shared::errors::OxyError;
use sea_orm::DatabaseConnection;

/// The platform database port the guards take, as router state carries it.
pub type PlatformDatabase = Arc<dyn PlatformDb<Error = OxyError>>;

/// Opens (or reuses) the platform database connection through `platform`.
pub(crate) async fn connect(
    platform: &dyn PlatformDb<Error = OxyError>,
) -> Result<DatabaseConnection, OxyError> {
    platform.connect().await
}

/// A platform database that is down: every connect fails. What the guards'
/// tests run against, so a test that reaches for the database sees the outage
/// branch rather than a real pool.
#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    pub(crate) struct NoDatabase;

    impl PlatformDb for NoDatabase {
        type Error = OxyError;

        fn connect(&self) -> entity::platform_db::ConnectFuture<'_, OxyError> {
            Box::pin(async {
                Err(OxyError::DBError(
                    "the platform database is down (test)".into(),
                ))
            })
        }

        fn master_key_text_for_signing(&self) -> Option<String> {
            None
        }

        fn seal(&self, _plaintext: &[u8]) -> Result<Vec<u8>, OxyError> {
            Err(OxyError::DBError("no master key (test)".into()))
        }

        fn open(&self, _sealed: &[u8]) -> Result<Vec<u8>, OxyError> {
            Err(OxyError::DBError("no master key (test)".into()))
        }

        fn seal_bound(&self, plaintext: &[u8], _aad: &[u8]) -> Result<Vec<u8>, OxyError> {
            self.seal(plaintext)
        }

        fn open_bound(&self, sealed: &[u8], _aad: &[u8]) -> Result<Vec<u8>, OxyError> {
            self.open(sealed)
        }
    }

    /// The port over [`NoDatabase`], as router state carries one.
    pub(crate) fn no_database() -> PlatformDatabase {
        Arc::new(NoDatabase)
    }
}
