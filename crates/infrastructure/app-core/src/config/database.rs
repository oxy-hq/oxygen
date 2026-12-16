//! What the control-plane Postgres pool's sessions are told about how long
//! they may wait: the two server-side timeouts `oxy-server` hands to
//! `oxy_platform::db::client` before the pool opens its first connection.
//!
//! They are here, and not read where the pool is built, because `oxy-platform`
//! sits beside this crate and can name no config of its own yet; the values
//! cross in plain seconds.
//!
//! **Both are off unless a deployment sets them, and that is deliberate.** The
//! pool has no timeout of either kind today, so each of these ends something
//! that currently runs to completion:
//!
//! * A session **idle inside a transaction** is not always a leak here. Some
//!   paths hold a transaction open while they work on another store: an
//!   Airhouse tenant provision holds its transaction-scoped advisory lock
//!   across Airhouse's calls (bounded, about 4.5 minutes at worst), and a
//!   preview schema's first create holds a row lock across `CREATE SCHEMA`.
//!   A timeout shorter than such a hold ends the session and releases the
//!   lock while the work still runs. The long holds (a sandbox's teardown and
//!   migrations, an app's Airhouse migrations, an overlay copy) hold a session
//!   lock with no transaction open since 2026-12-16
//!   (`oxy_platform::db::SessionLock`), so this timeout cannot reach them.
//!   Choose a value above the longest hold left, not above a typical request:
//!   `internal-docs/postgres-session-limits.md` lists them, and the value.
//! * A **statement** timeout also ends a session waiting on one of those
//!   locks, and the pool runs retention deletes, which are long on purpose.
//!   It suits a serve replica, so it is set per role.
//!
//! **Schema migrations are exempt from both.** They run on sessions of their
//! own (`oxy_platform::db::open_migration_pool`), opened with
//! `statement_timeout` and `idle_in_transaction_session_timeout` off and with
//! the `lock_timeout` of [`super::migration_session`], from every entry point:
//! the migrate job, and `oxy serve` or `oxy worker` migrating at boot after
//! these timeouts are installed. Until that pool existed they ran on this one,
//! and a statement timeout set for requests cancelled a long index build run
//! at boot.

/// The session timeouts of the control-plane pool. Permissive: a value that is
/// not a count of seconds is read as unset, with nothing refused.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DatabaseSessionConfig {
    /// `OXY_DATABASE_IDLE_IN_TRANSACTION_TIMEOUT_SECS`: Postgres'
    /// `idle_in_transaction_session_timeout`. `None` (unset, or `0`) sends
    /// nothing, which leaves the server's own setting in force.
    pub idle_in_transaction_secs: Option<u64>,
    /// `OXY_DATABASE_STATEMENT_TIMEOUT_SECS`: Postgres' `statement_timeout`.
    /// `None` (unset, or `0`) sends nothing.
    pub statement_secs: Option<u64>,
}

impl DatabaseSessionConfig {
    /// Parse the timeouts from `var`, a lookup over variable names.
    pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> Self {
        Self {
            idle_in_transaction_secs: seconds(var("OXY_DATABASE_IDLE_IN_TRANSACTION_TIMEOUT_SECS")),
            statement_secs: seconds(var("OXY_DATABASE_STATEMENT_TIMEOUT_SECS")),
        }
    }
}

/// `raw` as a timeout: a positive count of seconds, or `None`. `0` is how
/// Postgres spells "no timeout", and it reads as unset here for the same
/// reason anything unparseable does: nothing is sent, so nothing changes.
fn seconds(raw: Option<String>) -> Option<u64> {
    raw.and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|n| *n > 0)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn parse(pairs: &[(&str, &str)]) -> DatabaseSessionConfig {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        DatabaseSessionConfig::parse(&|name| map.get(name).cloned())
    }

    /// The default is today's behaviour: no session is ended by a timeout the
    /// deployment did not ask for.
    #[test]
    fn an_unconfigured_deployment_sets_no_timeout() {
        assert_eq!(parse(&[]), DatabaseSessionConfig::default());
        assert_eq!(parse(&[]).idle_in_transaction_secs, None);
        assert_eq!(parse(&[]).statement_secs, None);
    }

    #[test]
    fn each_timeout_is_taken_as_given_when_set() {
        let cfg = parse(&[
            ("OXY_DATABASE_IDLE_IN_TRANSACTION_TIMEOUT_SECS", " 1800 "),
            ("OXY_DATABASE_STATEMENT_TIMEOUT_SECS", "45"),
        ]);
        assert_eq!(cfg.idle_in_transaction_secs, Some(1800));
        assert_eq!(cfg.statement_secs, Some(45));
    }

    #[test]
    fn zero_and_unusable_values_read_as_unset() {
        for bad in ["0", "", "soon", "-5", "1.5", "10s"] {
            let cfg = parse(&[
                ("OXY_DATABASE_IDLE_IN_TRANSACTION_TIMEOUT_SECS", bad),
                ("OXY_DATABASE_STATEMENT_TIMEOUT_SECS", bad),
            ]);
            assert_eq!(cfg, DatabaseSessionConfig::default(), "{bad:?}");
        }
    }
}
