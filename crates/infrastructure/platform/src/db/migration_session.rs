//! The sessions the schema migrators run on: a small pool of its own, opened
//! beside the control-plane pool for the length of a migration run.
//!
//! Migrations ran on the control-plane pool itself until this existed, which
//! was wrong in both directions:
//!
//! * **Nothing bounded a lock wait.** An `ALTER TABLE` needs an exclusive lock,
//!   and while it waits for one behind a long transaction every later query on
//!   that table queues behind *it*. With a `lock_timeout` the statement fails
//!   after a few seconds instead, the migrate step fails loudly, and the table
//!   keeps serving.
//! * **The pool's own opt-in timeouts applied to migrations.** `oxy serve` and
//!   `oxy worker` install [`super::SessionTimeouts`] before they migrate, so a
//!   deployment that set a `statement_timeout` for its requests also cancelled
//!   a long index build or backfill run at boot, while the same migration run
//!   by the `oxy migrate` job (which installs none) went through.
//!
//! So a migration session is opened with exactly these settings, whatever the
//! entry point: the configured `lock_timeout`, and `statement_timeout` and
//! `idle_in_transaction_session_timeout` **off**.
//!
//! **Nothing leaks into the sessions that serve requests**, because nothing is
//! ever `SET` on one of them. The settings are startup options of *this*
//! pool's connections, and this pool is used by the migrators only and closed
//! when they finish. A startup option also covers a migration that opts out of
//! its transaction, and the connection that holds the advisory lock.
//!
//! `CREATE INDEX CONCURRENTLY` is the one statement the lock timeout must not
//! reach: `oxy_migration_tolerance::concurrently` runs it with the timeout off,
//! on one of this pool's sessions, and restores it.

use std::time::Duration;

use oxy_shared::errors::OxyError;
use sea_orm::{DatabaseConnection, SqlxPostgresConnector};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};

use super::auth_mode::{DatabaseAuthMode, IamConfig};
use super::client::build_pg_connect_options;
use super::direct::{Direct, DirectEndpoint, iam_at};
use super::iam::generate_auth_token;
use super::session_name::MIGRATION_APPLICATION_NAME;

/// Enough for the advisory-lock holder, the migrator's own transaction and one
/// pinned `CONCURRENTLY` session, with room to spare. The migrators run one
/// statement at a time.
const MAX_CONNECTIONS: u32 = 4;

/// The control-plane pool's own bound on waiting for a connection.
const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(30);

/// What a migration session is opened with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MigrationSessionSettings {
    /// Postgres' `lock_timeout`. `None` sends nothing for it, so whatever the
    /// server, the role or the DSN says applies (no timeout, unless one of
    /// them sets it).
    pub lock_timeout: Option<Duration>,
}

impl MigrationSessionSettings {
    /// The settings as startup options, `(name, value)`. `statement_timeout`
    /// and `idle_in_transaction_session_timeout` are always sent, as `0`: they
    /// come after any the control-plane pool's options carry, and the later of
    /// two `-c` settings is the one Postgres keeps.
    fn startup_options(self) -> Vec<(&'static str, String)> {
        let lock_timeout = self
            .lock_timeout
            .map(|timeout| ("lock_timeout", format!("{}ms", timeout.as_millis())));
        lock_timeout
            .into_iter()
            .chain([
                ("statement_timeout", "0".to_string()),
                ("idle_in_transaction_session_timeout", "0".to_string()),
            ])
            .collect()
    }

    /// `options`, a control-plane session's, as a migration session's: these
    /// settings, and the migration sessions' own name in place of the pool's.
    fn apply(self, options: PgConnectOptions) -> PgConnectOptions {
        options
            .options(self.startup_options())
            .application_name(MIGRATION_APPLICATION_NAME)
    }
}

/// A pool for one migration run, with `settings` on every session.
///
/// It reaches the database `app` reaches. With no `direct` endpoint it
/// connects where `app` does (same host, user and credentials: its connect
/// options are copied). With one, it connects there instead: the run holds a
/// session-level advisory lock and its sessions carry startup options, and a
/// transaction-mode pooler in front of the pool would keep neither
/// ([`super::direct`]). An IAM endpoint gets a token minted for its own host,
/// since a token is signed for one host and port.
///
/// Nothing is connected here: the first statement opens the first session, and
/// a failure to connect is that statement's error. Close it when the run ends
/// ([`close_migration_pool`]). The error is a direct endpoint this process
/// cannot use, or a token it could not mint for one.
///
/// With IAM authentication the token is good for new connections for about
/// fifteen minutes. The pool keeps the sessions it opens (no idle or lifetime
/// limit) and the migrators reuse them, so a long run needs no new connection;
/// one that loses a session after the token expired fails, and the migrate
/// step is run again.
pub async fn open_migration_pool(
    app: &DatabaseConnection,
    settings: MigrationSessionSettings,
    direct: &DirectEndpoint,
) -> Result<DatabaseConnection, OxyError> {
    let mode = DatabaseAuthMode::from_env()?;
    let options = match direct.resolve(mode)? {
        Direct::Pool => (*app.get_postgres_connection_pool().connect_options()).clone(),
        Direct::Url(url) => url.parse::<PgConnectOptions>().map_err(|e| {
            OxyError::Database(format!("OXY_DATABASE_DIRECT_URL is not a usable DSN: {e}"))
        })?,
        Direct::Host { host, port } => {
            let config = iam_at(&IamConfig::from_env()?, &host, port);
            let token = generate_auth_token(&config).await?;
            build_pg_connect_options(&config, &token)
        }
    };
    Ok(pool_with(settings.apply(options)))
}

fn pool_with(options: PgConnectOptions) -> DatabaseConnection {
    let pool = PgPoolOptions::new()
        .max_connections(MAX_CONNECTIONS)
        .min_connections(0)
        .acquire_timeout(ACQUIRE_TIMEOUT)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_lazy_with(options);
    SqlxPostgresConnector::from_sqlx_postgres_pool(pool)
}

/// End the migration run's sessions. Returns once they are closed.
pub async fn close_migration_pool(migration: &DatabaseConnection) {
    migration.get_postgres_connection_pool().close().await;
}

#[cfg(test)]
mod tests {
    use serial_test::serial;

    use super::*;

    /// The pool's own endpoint: no direct endpoint set.
    async fn open(
        app: &DatabaseConnection,
        settings: MigrationSessionSettings,
    ) -> DatabaseConnection {
        open_migration_pool(app, settings, &DirectEndpoint::default())
            .await
            .expect("a migration pool")
    }

    fn lazy_pool(options: PgConnectOptions) -> DatabaseConnection {
        SqlxPostgresConnector::from_sqlx_postgres_pool(
            PgPoolOptions::new().connect_lazy_with(options),
        )
    }

    fn startup_options_of(db: &DatabaseConnection) -> Option<String> {
        db.get_postgres_connection_pool()
            .connect_options()
            .get_options()
            .map(str::to_string)
    }

    /// The two timeouts a deployment may put on its request sessions are
    /// switched off for a migration session, and switched off *after* them:
    /// Postgres keeps the later of two `-c` settings.
    #[tokio::test]
    #[serial]
    async fn a_migration_session_overrides_the_request_timeouts_it_was_copied_with() {
        let app = lazy_pool(PgConnectOptions::new().host("db.invalid").options([
            ("idle_in_transaction_session_timeout", "1800000ms"),
            ("statement_timeout", "45000ms"),
        ]));
        let settings = MigrationSessionSettings {
            lock_timeout: Some(Duration::from_secs(5)),
        };

        let migration = open(&app, settings).await;

        assert_eq!(
            startup_options_of(&migration).as_deref(),
            Some(
                "-c idle_in_transaction_session_timeout=1800000ms -c statement_timeout=45000ms \
                 -c lock_timeout=5000ms -c statement_timeout=0 \
                 -c idle_in_transaction_session_timeout=0"
            )
        );
        // The pool the options were copied from is untouched: nothing a
        // migration needs reaches a session that serves requests.
        assert_eq!(
            startup_options_of(&app).as_deref(),
            Some("-c idle_in_transaction_session_timeout=1800000ms -c statement_timeout=45000ms")
        );
    }

    /// `0` (no lock timeout) sends no `lock_timeout` at all, and the other two
    /// are still switched off.
    #[tokio::test]
    #[serial]
    async fn without_a_lock_timeout_only_the_request_timeouts_are_switched_off() {
        let app = lazy_pool(PgConnectOptions::new().host("db.invalid"));
        let migration = open(&app, MigrationSessionSettings::default()).await;
        assert_eq!(
            startup_options_of(&migration).as_deref(),
            Some("-c statement_timeout=0 -c idle_in_transaction_session_timeout=0")
        );
    }

    /// It is another pool reaching the same database, small, and it keeps its
    /// sessions for the whole run.
    #[tokio::test]
    #[serial]
    async fn the_migration_pool_is_its_own_small_pool_on_the_same_database() {
        let app = lazy_pool(
            PgConnectOptions::new()
                .host("db.invalid")
                .port(6543)
                .username("oxy_app")
                .database("oxydb"),
        );
        let migration = open(&app, MigrationSessionSettings::default()).await;
        let pool = migration.get_postgres_connection_pool();

        let options = pool.connect_options();
        assert_eq!(options.get_host(), "db.invalid");
        assert_eq!(options.get_port(), 6543);
        assert_eq!(options.get_username(), "oxy_app");
        assert_eq!(options.get_database(), Some("oxydb"));
        assert_eq!(pool.options().get_max_connections(), MAX_CONNECTIONS);
        assert_eq!(pool.options().get_idle_timeout(), None);
        assert_eq!(pool.options().get_max_lifetime(), None);
        assert_eq!(pool.size(), 0, "nothing connects until a statement runs");
    }

    /// Against a real Postgres, skipped without `OXY_DATABASE_URL`: what each
    /// pool's sessions actually hold. It reads settings and writes nothing.
    #[tokio::test]
    #[serial]
    async fn migration_sessions_hold_the_settings_and_request_sessions_keep_theirs() {
        let Ok(url) = std::env::var("OXY_DATABASE_URL") else {
            return;
        };
        let request_options: PgConnectOptions = url.parse().expect("OXY_DATABASE_URL parses");
        let app = lazy_pool(request_options.options([
            ("idle_in_transaction_session_timeout", "1800000ms"),
            ("statement_timeout", "45000ms"),
        ]));
        let migration = open(
            &app,
            MigrationSessionSettings {
                lock_timeout: Some(Duration::from_millis(2500)),
            },
        )
        .await;

        let show = |db: &DatabaseConnection, setting: &'static str| {
            let pool = db.get_postgres_connection_pool().clone();
            async move {
                sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(format!("SHOW {setting}")))
                    .fetch_one(&pool)
                    .await
                    .expect("SHOW")
            }
        };

        assert_eq!(show(&migration, "lock_timeout").await, "2500ms");
        assert_eq!(show(&migration, "statement_timeout").await, "0");
        assert_eq!(
            show(&migration, "idle_in_transaction_session_timeout").await,
            "0"
        );
        // Opening, using and closing the migration pool changes nothing on a
        // request session.
        close_migration_pool(&migration).await;
        assert_eq!(show(&app, "lock_timeout").await, "0");
        assert_eq!(show(&app, "statement_timeout").await, "45s");
        assert_eq!(
            show(&app, "idle_in_transaction_session_timeout").await,
            "30min"
        );
    }

    /// With a direct URL the migration sessions connect there, carrying the
    /// migration settings, and copy nothing from the pool, which may be a
    /// transaction-mode pooler that would drop the lock and the options.
    #[tokio::test]
    #[serial]
    async fn a_direct_url_takes_the_migration_sessions_past_the_pool() {
        unsafe { std::env::remove_var("OXY_DATABASE_AUTH_MODE") };
        let app = lazy_pool(
            PgConnectOptions::new()
                .host("pooler.invalid")
                .port(6432)
                .options([("statement_timeout", "45000ms")]),
        );
        let direct = DirectEndpoint {
            url: Some("postgresql://oxy_app:pw@instance.invalid:5432/oxydb".into()),
            ..Default::default()
        };
        let migration = open_migration_pool(
            &app,
            MigrationSessionSettings {
                lock_timeout: Some(Duration::from_secs(5)),
            },
            &direct,
        )
        .await
        .expect("a migration pool");
        let options = migration.get_postgres_connection_pool().connect_options();
        assert_eq!(options.get_host(), "instance.invalid");
        assert_eq!(options.get_port(), 5432);
        assert_eq!(options.get_database(), Some("oxydb"));
        assert_eq!(
            startup_options_of(&migration).as_deref(),
            Some(
                "-c lock_timeout=5000ms -c statement_timeout=0 -c idle_in_transaction_session_timeout=0"
            )
        );
    }

    /// An endpoint for the other auth mode is an error, not the pool.
    #[tokio::test]
    #[serial]
    async fn a_direct_host_in_password_mode_is_refused() {
        unsafe { std::env::remove_var("OXY_DATABASE_AUTH_MODE") };
        let app = lazy_pool(PgConnectOptions::new().host("db.invalid"));
        let direct = DirectEndpoint {
            host: Some("instance.invalid".into()),
            ..Default::default()
        };
        let err = open_migration_pool(&app, MigrationSessionSettings::default(), &direct)
            .await
            .err()
            .expect("refused");
        assert!(err.to_string().contains("OXY_DATABASE_DIRECT_URL"), "{err}");
    }

    /// Against a real Postgres, skipped without `OXY_DATABASE_URL`: with the
    /// pool's endpoint unreachable and the direct one the real database, the
    /// migration run still gets sessions, its settings and the advisory lock.
    #[tokio::test]
    #[serial]
    async fn migration_sessions_work_through_the_direct_endpoint_alone() {
        let Ok(url) = std::env::var("OXY_DATABASE_URL") else {
            return;
        };
        unsafe { std::env::remove_var("OXY_DATABASE_AUTH_MODE") };
        let unreachable = lazy_pool(PgConnectOptions::new().host("127.0.0.1").port(1));
        let direct = DirectEndpoint {
            url: Some(url),
            ..Default::default()
        };
        let migration = open_migration_pool(
            &unreachable,
            MigrationSessionSettings {
                lock_timeout: Some(Duration::from_millis(2500)),
            },
            &direct,
        )
        .await
        .expect("a migration pool");
        let pool = migration.get_postgres_connection_pool().clone();
        let lock: String = sqlx::query_scalar("SHOW lock_timeout")
            .fetch_one(&pool)
            .await
            .expect("a direct session");
        assert_eq!(lock, "2500ms");
        let mut held = pool.acquire().await.expect("a held session");
        let key: i64 = 0x6f78_795f_7465_7374;
        let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
            .bind(key)
            .fetch_one(&mut *held)
            .await
            .expect("lock");
        assert!(locked);
        let unlocked: bool = sqlx::query_scalar("SELECT pg_advisory_unlock($1)")
            .bind(key)
            .fetch_one(&mut *held)
            .await
            .expect("unlock");
        assert!(unlocked, "the session that took the lock released it");
        drop(held);
        close_migration_pool(&migration).await;
    }
}
