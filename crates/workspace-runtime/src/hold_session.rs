//! The session the write hold's connector runs a database under
//! ([`agentic_connector::write_hold::connector::Session`]), chosen from the
//! database's configured type. The hold itself went to `agentic-connector` in
//! domain S3-7 (CA-b); this choice stays here because it reads the workspace's
//! config (`oxy-config`), which `agentic-connector` may not name.

use agentic_connector::write_hold::connector::Session;
use oxy_config::model::DatabaseType;
use oxy_config::workspace_source::WorkspaceConfig;

/// The session for a database of `database_type`: Redshift reports the
/// Postgres dialect but is not known to accept the read-only `SET`, so the
/// classifier is its whole guard.
pub fn session_for_type(database_type: &DatabaseType) -> Session {
    match database_type {
        DatabaseType::Redshift(_) => Session::ClassifierOnly,
        _ => Session::ReadOnly,
    }
}

/// The session for `database` in `config`; [`Session::ReadOnly`] when it
/// does not resolve (a non-Postgres connector ignores it).
pub fn session_of(config: &dyn WorkspaceConfig, database: &str) -> Session {
    config
        .resolve_database(database)
        .map(|db| session_for_type(&db.database_type))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Redshift, told apart by its configured type, gets no session `SET`
    /// (the connector half of this pin is `redshift_gets_no_session_set`).
    #[test]
    fn redshift_is_classifier_only() {
        let redshift: DatabaseType =
            serde_yaml::from_str("type: redshift\nhost: h\nuser: u\ndatabase: d\n")
                .expect("a redshift database type");
        assert_eq!(session_for_type(&redshift), Session::ClassifierOnly);
    }
}
