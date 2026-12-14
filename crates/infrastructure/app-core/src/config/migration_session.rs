//! What a schema-migration session is told about waiting for a lock.
//!
//! The migrators run on sessions of their own
//! (`oxy_platform::db::open_migration_pool`), opened with a `lock_timeout`.
//! An `ALTER TABLE` needs an exclusive lock on its table; while it waits for
//! one behind a long transaction, every later query on that table waits behind
//! it. With the timeout it is cancelled after a few seconds instead, the
//! migrate step fails naming this variable, and the table keeps serving. Run
//! the step again once the long transaction has ended: a migration that timed
//! out left no ledger row, so it is simply still pending.
//!
//! **On by default**, unlike the request sessions' timeouts
//! ([`super::database`]): a migration is the one caller for which failing fast
//! is always the better outcome. `CREATE INDEX CONCURRENTLY` is exempt, since
//! it waits for old transactions by design
//! (`oxy_migration_tolerance::concurrently`).
//!
//! `oxy-server` hands the value to the pool
//! (`crates/server/src/cli/commands/migrate.rs`); `oxy-platform` sits beside
//! this crate and reads no config.

/// The variable. Seconds.
pub const LOCK_TIMEOUT_VAR: &str = "OXY_MIGRATION_LOCK_TIMEOUT_SECS";

/// Long enough for a short transaction to finish and let the migration in,
/// short enough that a table's traffic is not noticeably held when one does
/// not.
pub const DEFAULT_LOCK_TIMEOUT_SECS: u64 = 5;

/// `OXY_MIGRATION_LOCK_TIMEOUT_SECS`: seconds a migration statement may wait
/// for a lock, or `None` for no timeout. Unset, or anything that is not a
/// count of seconds, is the default (5): a typo must not switch the bound
/// off. `0` is how Postgres spells "no timeout", and it is the one way to ask
/// for none here.
pub fn parse_lock_timeout_secs(var: &dyn Fn(&str) -> Option<String>) -> Option<u64> {
    let secs = var(LOCK_TIMEOUT_VAR)
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_LOCK_TIMEOUT_SECS);
    (secs > 0).then_some(secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: Option<&str>) -> Option<u64> {
        parse_lock_timeout_secs(&|name| {
            assert_eq!(name, LOCK_TIMEOUT_VAR);
            raw.map(str::to_string)
        })
    }

    #[test]
    fn an_unconfigured_deployment_gets_the_default_bound() {
        assert_eq!(parse(None), Some(DEFAULT_LOCK_TIMEOUT_SECS));
    }

    #[test]
    fn a_count_of_seconds_is_taken_as_given() {
        assert_eq!(parse(Some(" 30 ")), Some(30));
        assert_eq!(parse(Some("1")), Some(1));
    }

    #[test]
    fn zero_is_the_only_way_to_switch_it_off() {
        assert_eq!(parse(Some("0")), None);
        for unusable in ["", "off", "-1", "2.5", "5s"] {
            assert_eq!(
                parse(Some(unusable)),
                Some(DEFAULT_LOCK_TIMEOUT_SECS),
                "{unusable:?}"
            );
        }
    }
}
