//! What this process's sessions on the control-plane Postgres are called:
//! `application_name`, sent in each connection's startup packet so it holds for
//! every physical connection a pool ever opens, including those opened after an
//! IAM token refresh.
//!
//! The point is `pg_stat_activity`: with every Oxy session named for the role
//! that opened it (`oxy-serve`, `oxy-worker`, `oxy-migrate`, …), which role
//! holds a lock, a connection slot or a long transaction can be read from the
//! database instead of guessed from a client address.
//!
//! Three kinds of session, three names:
//!
//! * the process pool ([`super::client`]): the configured name;
//! * a dedicated `LISTEN` connection ([`super::listener`]): the name plus
//!   `-listen`, since it is long-lived and always idle by design;
//! * a schema-migration session ([`super::migration_session`]): `oxy-migrate`,
//!   whichever command runs the migrators, so a stalled deploy's session is the
//!   one with that name.
//!
//! `oxy-server` decides the name from the command and the fleet role and hands
//! it in with [`configure_application_name`] before the first connection; this
//! crate reads no config. A process that never calls it (a test, a tool built
//! on this crate) sends no name, as before this existed.

use sqlx::postgres::PgConnectOptions;
use tokio::sync::OnceCell;

/// Postgres truncates `application_name` past `NAMEDATALEN - 1` bytes.
const MAX_LEN: usize = 63;

/// The name every migration session carries.
pub const MIGRATION_APPLICATION_NAME: &str = "oxy-migrate";

static APPLICATION_NAME: OnceCell<String> = OnceCell::const_new();

/// Name this process's sessions `name`. Call it before the first
/// [`super::establish_connection`]: a session already open keeps the name it was
/// opened with. The first call wins, and the return says whether this was it.
pub fn configure_application_name(name: &str) -> bool {
    APPLICATION_NAME.set(sanitize(name)).is_ok()
}

/// The configured name, if any.
fn configured() -> Option<&'static str> {
    APPLICATION_NAME.get().map(String::as_str)
}

/// `options` named for the process pool. Untouched when nothing was
/// configured.
pub(super) fn apply_pool_name(options: PgConnectOptions) -> PgConnectOptions {
    match configured() {
        Some(name) => options.application_name(name),
        None => options,
    }
}

/// The name a session holding a long advisory lock carries
/// (`super::session_lock`), if this process has one: `oxy-worker-lock` reads
/// as "a lock held, no transaction open" in `pg_stat_activity`.
pub(super) fn lock_application_name() -> Option<String> {
    configured().map(|name| sanitize(&format!("{name}-lock")))
}

/// The name a dedicated `LISTEN` connection carries, if this process has one.
/// Read per connect: a listener factory can be built before `main` names the
/// process.
pub(super) fn listener_application_name() -> Option<String> {
    configured().map(|name| sanitize(&format!("{name}-listen")))
}

/// `name` as Postgres will keep it: printable ASCII (a space becomes `-`,
/// anything else `?`), at most 63 bytes, and never empty.
fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| match c {
            c if c.is_ascii_graphic() => c,
            ' ' => '-',
            _ => '?',
        })
        .take(MAX_LEN)
        .collect();
    if cleaned.is_empty() {
        "oxy".to_string()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_kept_as_postgres_will_show_it() {
        assert_eq!(sanitize("oxy-serve"), "oxy-serve");
        assert_eq!(sanitize(" oxy serve "), "oxy-serve");
        assert_eq!(sanitize("oxy-é"), "oxy-?");
        assert_eq!(sanitize(""), "oxy");
        assert_eq!(sanitize(&"x".repeat(100)).len(), MAX_LEN);
    }

    /// A long name keeps its `-listen` suffix inside the limit by truncation of
    /// the whole, so the two kinds of session stay told apart for every name
    /// the server actually configures (all far shorter than the limit).
    #[test]
    fn the_listen_suffix_fits_every_configured_name() {
        for name in [
            "oxy",
            "oxy-serve",
            "oxy-worker",
            "oxy-ide",
            "oxy-decision-run",
            "oxy-cli",
        ] {
            assert_eq!(
                sanitize(&format!("{name}-listen")),
                format!("{name}-listen")
            );
        }
    }

    #[test]
    fn an_unconfigured_process_leaves_the_connect_options_alone() {
        // Nothing in this test binary configures a name.
        assert_eq!(configured(), None);
        let options = apply_pool_name(PgConnectOptions::new());
        assert_eq!(options.get_application_name(), None);
        assert_eq!(listener_application_name(), None);
    }
}
