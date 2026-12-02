//! How many sandbox OLTP branches an org may hold and how far back one may be
//! forked (domain CA4): the limits and the checks a plane choice is held to at
//! request time, pure but for the two env vars they read. `oxy-oltp`
//! re-exports them (`env_branches`), where the cut applies the same checks.

use chrono::{DateTime, Duration, Utc};

/// The env var that caps how many environment branches one org may hold.
pub const MAX_ENV: &str = "OXY_APP_ENV_OLTP_BRANCHES_MAX";
/// The cap when [`MAX_ENV`] is unset or unparsable.
pub const MAX_DEFAULT: u64 = 8;

/// The env var for how many hours back a branch may be forked.
pub const HISTORY_ENV: &str = "OXY_OLTP_BRANCH_HISTORY_HOURS";
/// The window when [`HISTORY_ENV`] is unset or unparsable.
pub const HISTORY_DEFAULT_HOURS: i64 = 24;

/// How far ahead of the server's clock a fork point may sit before it is
/// refused as "in the future" — clock skew between a caller and the server.
pub const FUTURE_SLACK_SECONDS: i64 = 60;

/// The most environment branches one org may hold.
pub fn max_per_org() -> u64 {
    parse_max(std::env::var(MAX_ENV).ok().as_deref())
}

/// What a refusal at the cap says: the org's `others` branches, the `max` it
/// may hold, and the way out. One text for the request-time check
/// (`PlaneSpec::validate`) and the cut's own (`cut_env_branch`), so a person
/// reads the same sentence whichever caught it.
pub fn cap_refusal(others: u64, max: u64) -> String {
    format!(
        "this org has {others} sandbox OLTP branches, the most {MAX_ENV} allows ({max}); use \
         --plane oltp=schema, the cheap mode, or delete a sandbox"
    )
}

pub fn parse_max(raw: Option<&str>) -> u64 {
    parse_or_default(MAX_ENV, raw, MAX_DEFAULT)
}

fn history_hours() -> i64 {
    parse_or_default(
        HISTORY_ENV,
        std::env::var(HISTORY_ENV).ok().as_deref(),
        HISTORY_DEFAULT_HOURS,
    )
}

/// `raw` parsed, or `default` — loudly, since a typo'd limit that silently
/// reverts is one nobody finds until it bites.
fn parse_or_default<T: std::str::FromStr + Copy>(name: &str, raw: Option<&str>, default: T) -> T {
    let Some(raw) = raw else { return default };
    raw.trim().parse().unwrap_or_else(|_| {
        tracing::warn!(env = name, value = raw, "unparsable; using the default");
        default
    })
}

/// Whether `at` is a fork point the server will cut: not in the future, and no
/// older than the window of history the provider keeps. `Err` names which.
pub fn check_fork_at(at: DateTime<Utc>, now: DateTime<Utc>) -> Result<(), String> {
    check_fork_at_within(at, now, history_hours())
}

pub fn check_fork_at_within(
    at: DateTime<Utc>,
    now: DateTime<Utc>,
    hours: i64,
) -> Result<(), String> {
    if at > now + Duration::seconds(FUTURE_SLACK_SECONDS) {
        return Err(format!("the fork point {at} is in the future (now {now})"));
    }
    if at < now - Duration::hours(hours) {
        return Err(format!(
            "the fork point {at} is older than the {hours} hours of history the database keeps"
        ));
    }
    Ok(())
}
