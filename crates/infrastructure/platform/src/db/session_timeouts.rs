//! Server-side timeouts for the platform pool's sessions, sent as connection
//! startup options. Beside [`super::client`], which applies them to both ways
//! it opens a connection (password and IAM token).

use std::time::Duration;

use sqlx::postgres::PgConnectOptions;
use tokio::sync::OnceCell;

/// Server-side timeouts every session of the pool is opened with. `None` sends
/// nothing for that timeout, so the server's own setting applies; that is the
/// default for both.
///
/// The values and the reasons they are off unless a deployment sets them are
/// `oxy_surface_core::config::database`'s; `oxy-server` hands them in with
/// [`configure_session_timeouts`], because this crate sits beside the config
/// module and cannot read it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionTimeouts {
    /// Postgres' `idle_in_transaction_session_timeout`.
    pub idle_in_transaction: Option<Duration>,
    /// Postgres' `statement_timeout`.
    pub statement: Option<Duration>,
}

static SESSION_TIMEOUTS: OnceCell<SessionTimeouts> = OnceCell::const_new();

/// Set the timeouts the pool's sessions are opened with. Call it before the
/// first [`establish_connection`]: a session already open keeps what it was
/// opened with. The first call wins, and the return says whether this was it.
pub fn configure_session_timeouts(timeouts: SessionTimeouts) -> bool {
    SESSION_TIMEOUTS.set(timeouts).is_ok()
}

/// What [`configure_session_timeouts`] stored, or none: a process that never
/// called it (a CLI command, the migration binary, a test) opens sessions
/// exactly as it did before these existed.
pub(super) fn session_timeouts() -> SessionTimeouts {
    SESSION_TIMEOUTS.get().copied().unwrap_or_default()
}

impl SessionTimeouts {
    /// The settings as startup options, `(name, value)`. They travel in the
    /// connection's startup packet (`options=-c name=value`), so they hold for
    /// the session's whole life with no statement to run, and a connection the
    /// pool opens later (after an IAM token refresh, say) carries them too.
    ///
    /// A pooler in transaction mode does not pass startup options through. If
    /// one is put in front of this database, these move to the role
    /// (`ALTER ROLE ... SET`).
    fn startup_options(self) -> Vec<(&'static str, String)> {
        let millis = |d: Duration| format!("{}ms", d.as_millis());
        [
            (
                "idle_in_transaction_session_timeout",
                self.idle_in_transaction,
            ),
            ("statement_timeout", self.statement),
        ]
        .into_iter()
        .filter_map(|(name, timeout)| Some((name, millis(timeout?))))
        .collect()
    }

    /// `options` with these settings added. Left untouched when there are
    /// none: sqlx would otherwise send an empty `options` parameter.
    pub(super) fn apply(self, options: PgConnectOptions) -> PgConnectOptions {
        match self.startup_options() {
            settings if settings.is_empty() => options,
            settings => options.options(settings),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default must be today's connection: no `options` parameter at all,
    /// not an empty one.
    #[test]
    fn no_timeouts_leave_the_connect_options_untouched() {
        let options = SessionTimeouts::default().apply(PgConnectOptions::new());
        assert_eq!(options.get_options(), None);
    }

    #[test]
    fn each_timeout_set_becomes_a_startup_option() {
        let both = SessionTimeouts {
            idle_in_transaction: Some(Duration::from_secs(1800)),
            statement: Some(Duration::from_secs(45)),
        };
        assert_eq!(
            both.apply(PgConnectOptions::new()).get_options(),
            Some("-c idle_in_transaction_session_timeout=1800000ms -c statement_timeout=45000ms")
        );

        let one = SessionTimeouts {
            idle_in_transaction: None,
            statement: Some(Duration::from_secs(45)),
        };
        assert_eq!(
            one.apply(PgConnectOptions::new()).get_options(),
            Some("-c statement_timeout=45000ms")
        );
    }

    /// A DSN that already carries `options` keeps them: the timeouts are added.
    #[test]
    fn timeouts_are_added_to_options_the_dsn_already_set() {
        let timeouts = SessionTimeouts {
            idle_in_transaction: Some(Duration::from_secs(60)),
            statement: None,
        };
        let options = timeouts.apply(PgConnectOptions::new().options([("geqo", "off")]));
        assert_eq!(
            options.get_options(),
            Some("-c geqo=off -c idle_in_transaction_session_timeout=60000ms")
        );
    }
}
