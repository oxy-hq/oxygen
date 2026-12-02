//! What a promote did to an app's change capture, and why one could not
//! install it: the vocabulary the publish saga's `OltpInstalls` port
//! (`crate::publisher`) names. The install itself (the store connection, the
//! plan, the capture SQL) is `oxy-api-custom-apps`' `oltp_changes::install`.

use crate::app_migrations::types::MigrationError;

/// What one promote did to the app's capture, by table name.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct InstallSummary {
    /// Captured from this promote on, and not before.
    pub installed: Vec<String>,
    /// Captured before; its captured columns or key changed, so it records a
    /// new `schema_version`.
    pub reshaped: Vec<String>,
    /// No longer declared: its capture was removed and its shapes kept.
    pub removed: Vec<String>,
}

impl InstallSummary {
    pub fn is_empty(&self) -> bool {
        self.installed.is_empty() && self.reshaped.is_empty() && self.removed.is_empty()
    }

    /// One line for the promote's log; empty when nothing changed, so a caller
    /// can test it and log.
    pub fn summary(&self) -> String {
        let parts: Vec<String> = [
            ("installed on", &self.installed),
            ("reshaped on", &self.reshaped),
            ("removed from", &self.removed),
        ]
        .into_iter()
        .filter(|(_, tables)| !tables.is_empty())
        .map(|(verb, tables)| format!("{verb} {}", tables.join(", ")))
        .collect();
        if parts.is_empty() {
            String::new()
        } else {
            format!("change capture {}", parts.join("; "))
        }
    }
}

/// Why capture could not be installed. Two answers to "whose problem is
/// this", as [`MigrationError`] gives them, and surfaced the same way.
#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    /// The build declares what its store cannot capture as it stands: a table
    /// missing after the migrations or without a primary key, a reserved
    /// column, a bad `exclude`, a name the capture SQL refuses. The author
    /// changes the build; the same promote again changes nothing.
    #[error("{0}")]
    Author(String),
    /// The store or the platform failed around the install: unreachable, not
    /// provisioned, a statement that failed. The same promote again may pass.
    #[error("{0}")]
    Infra(String),
}

/// What [`MigrationError::Infra`] says was being applied.
pub const APPLYING: &str = "change capture (oltpChanges)";

/// Onto a migration's own surfaces: an author error is refused like a bad
/// `migrations` block (`422`, `migration_failed` on a promote), an infra
/// error like a store that dropped mid-apply (`409`, retryable).
impl From<InstallError> for MigrationError {
    fn from(e: InstallError) -> Self {
        match e {
            InstallError::Author(message) => MigrationError::BadManifest(message),
            InstallError::Infra(message) => MigrationError::Infra {
                filename: APPLYING.to_string(),
                message,
            },
        }
    }
}
