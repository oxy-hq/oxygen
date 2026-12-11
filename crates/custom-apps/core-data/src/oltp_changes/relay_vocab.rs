//! The OLTP change stream relay's names and timings that callers outside the
//! relay read: the environment it ships, the host's nudge debounce, and the
//! names of what it writes in Airhouse. Down from `oxy-api-custom-apps`'
//! `oltp_changes::relay` in custom-apps split C5-prep, so the staff console's
//! data-flow view and the functions host name them without naming the relay.

use std::time::Duration;

/// The environment the relay ships, and the one every MAC is verified for.
pub const PRODUCTION: &str = "production";

/// How long a process waits before nudging the relay again for the same
/// (org, environment). The relay's re-drain margin must stay longer (asserted
/// beside it, `oltp_changes::relay::REDRAIN_MARGIN`).
pub const NUDGE_DEBOUNCE: Duration = Duration::from_secs(5);

/// `writer`'s schema in Airhouse: `oltp_<writer>`, never the app's own
/// `app_<writer>`, which the app's credential can write.
pub fn schema_name(writer: &str) -> String {
    format!("oltp_{writer}")
}

/// The change table of declared table `table`, unqualified: `<table>__changes`,
/// as the relay's `render::columns_sql` names it.
pub fn changes_table_name(table: &str) -> String {
    format!("{table}__changes")
}
