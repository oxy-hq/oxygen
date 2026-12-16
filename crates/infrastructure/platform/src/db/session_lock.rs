//! A control-plane advisory lock held while work runs on another store, with
//! no transaction open.
//!
//! The paths that guard work elsewhere (a sandbox's teardown, an app's
//! Airhouse migrations, an overlay copy) used to take
//! `pg_advisory_xact_lock` in a transaction of their own and leave it idle
//! until the work was done. A session `idle_in_transaction_session_timeout`
//! shorter than the work ends that session, which releases the lock while the
//! work still runs, with no error anywhere. That is what kept the timeout off
//! in production (`internal-docs/postgres-session-limits.md`).
//!
//! [`SessionLock`] takes a **session-level** lock (`pg_try_advisory_lock`) on
//! a connection of its own and opens no transaction, so the session is `idle`,
//! never `idle in transaction`, and neither session timeout can end it. The
//! lock space is the one `pg_advisory_xact_lock` uses: a session lock and a
//! transaction lock on the same key exclude each other, so a path converted
//! here still excludes every other taker of its key, converted or not.
//!
//! **A cancelled holder cannot leave the lock behind.** A session lock outlives
//! the code that took it, which is why these paths used transaction locks: on
//! a connection returned to the pool it would stay held. The connection that
//! holds this one never goes back to the pool. [`SessionLock::release`]
//! unlocks and closes it; a holder dropped without it (a cancelled task, a
//! panic, a timeout around the work) closes it on drop, and the server
//! releases a closed session's locks.
//!
//! **Where it connects.** Behind a transaction-mode pooler a session lock would
//! stay on whichever server session the pooler picked, so the lock session
//! connects to the deployment's direct endpoint when one is set
//! ([`configure_lock_sessions`], `super::direct`), as `LISTEN` does. With
//! none, it is a connection of the pool's, closed instead of returned: it
//! counts against the pool's size for as long as it is held, as the
//! transaction it replaces did.

use std::time::Duration;

use oxy_shared::errors::OxyError;
use sea_orm::{DatabaseBackend, DatabaseConnection};
use sqlx::pool::PoolConnection;
use sqlx::postgres::PgConnection;
use sqlx::{Connection, Postgres};
use tokio::sync::OnceCell;

use super::direct::{DirectEndpoint, direct_connect_options};
use super::session_name::lock_application_name;

static LOCK_DIRECT: OnceCell<DirectEndpoint> = OnceCell::const_new();

/// Set where lock sessions connect: the deployment's direct endpoint, the one
/// `LISTEN` uses. The first call wins, and the return says whether this was
/// it. A process that never calls it (a CLI command, a test) takes its lock
/// sessions from the pool.
pub fn configure_lock_sessions(direct: DirectEndpoint) -> bool {
    LOCK_DIRECT.set(direct).is_ok()
}

/// An advisory-lock key, in the one key space both lock scopes share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdvisoryKey {
    /// A 64-bit key, as `pg_advisory_lock(bigint)` takes it.
    Id(i64),
    /// A text key, hashed by Postgres as `hashtextextended(text, 0)`: the same
    /// key a `pg_advisory_xact_lock(hashtextextended($1, 0))` takes.
    Text(String),
}

impl AdvisoryKey {
    fn try_lock_sql(&self) -> &'static str {
        match self {
            Self::Id(_) => "SELECT pg_try_advisory_lock($1)",
            Self::Text(_) => "SELECT pg_try_advisory_lock(hashtextextended($1, 0))",
        }
    }

    fn unlock_sql(&self) -> &'static str {
        match self {
            Self::Id(_) => "SELECT pg_advisory_unlock($1)",
            Self::Text(_) => "SELECT pg_advisory_unlock(hashtextextended($1, 0))",
        }
    }

    async fn run(&self, sql: &'static str, conn: &mut PgConnection) -> Result<bool, sqlx::Error> {
        let query = sqlx::query_scalar::<_, bool>(sql);
        match self {
            Self::Id(key) => query.bind(*key).fetch_one(conn).await,
            Self::Text(key) => query.bind(key.as_str()).fetch_one(conn).await,
        }
    }
}

/// The connection a lock is held on.
enum Session {
    /// One of the pool's, set to close on drop.
    Pooled(PoolConnection<Postgres>),
    /// One of its own, on the direct endpoint.
    Direct(PgConnection),
}

impl Session {
    fn conn(&mut self) -> &mut PgConnection {
        match self {
            Self::Pooled(conn) => conn,
            Self::Direct(conn) => conn,
        }
    }

    async fn close(self) {
        let _ = match self {
            Self::Pooled(conn) => conn.close().await,
            Self::Direct(conn) => conn.close().await,
        };
    }
}

/// A session-level advisory lock, held until [`release`](Self::release) or
/// drop. See the module docs.
pub struct SessionLock {
    session: Session,
    key: AdvisoryKey,
}

impl SessionLock {
    /// Take the lock if nobody holds it: `None` when someone does, in either
    /// scope. The error is a session that could not be opened, or a lock
    /// statement that failed.
    pub async fn try_acquire(
        app: &DatabaseConnection,
        key: AdvisoryKey,
    ) -> Result<Option<Self>, OxyError> {
        let mut session = open(app).await?;
        let got = key
            .run(key.try_lock_sql(), session.conn())
            .await
            .map_err(|e| OxyError::Database(format!("take the advisory lock: {e}")))?;
        if !got {
            session.close().await;
            return Ok(None);
        }
        name_the_session(&mut session).await;
        Ok(Some(Self { session, key }))
    }

    /// [`try_acquire`](Self::try_acquire), polled on one session until `wait`
    /// has passed: `None` when it is still held then. Polled rather than
    /// blocking in `pg_advisory_lock`, whose wait is one statement: it holds
    /// a snapshot for as long as it waits, and a statement timeout cancels it.
    pub async fn acquire(
        app: &DatabaseConnection,
        key: AdvisoryKey,
        wait: Duration,
    ) -> Result<Option<Self>, OxyError> {
        let deadline = tokio::time::Instant::now() + wait;
        let mut session = open(app).await?;
        let mut pause = Duration::from_millis(50);
        loop {
            let got = key
                .run(key.try_lock_sql(), session.conn())
                .await
                .map_err(|e| OxyError::Database(format!("take the advisory lock: {e}")))?;
            if got {
                name_the_session(&mut session).await;
                return Ok(Some(Self { session, key }));
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                session.close().await;
                return Ok(None);
            }
            tokio::time::sleep(pause.min(deadline - now)).await;
            pause = (pause * 2).min(Duration::from_secs(1));
        }
    }

    /// Let the lock go and close its session. A failed unlock is moot: the
    /// session closing releases it too.
    pub async fn release(mut self) {
        let _ = self
            .key
            .run(self.key.unlock_sql(), self.session.conn())
            .await;
        self.session.close().await;
    }

    /// The holding session's backend, for tests that read `pg_stat_activity`.
    #[cfg(test)]
    async fn backend_pid(&mut self) -> i32 {
        sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(self.session.conn())
            .await
            .expect("pg_backend_pid")
    }
}

/// A session for a lock: on the direct endpoint when one is configured, else
/// one of `app`'s connections that is closed rather than returned.
async fn open(app: &DatabaseConnection) -> Result<Session, OxyError> {
    if app.get_database_backend() != DatabaseBackend::Postgres {
        return Err(OxyError::Database(
            "an advisory lock session needs PostgreSQL".to_string(),
        ));
    }
    let direct = LOCK_DIRECT.get().cloned().unwrap_or_default();
    match direct_connect_options(&direct).await? {
        Some(options) => {
            let options = match lock_application_name() {
                Some(name) => options.application_name(&name),
                None => options,
            };
            PgConnection::connect_with(&options)
                .await
                .map(Session::Direct)
                .map_err(|e| OxyError::Database(format!("open an advisory lock session: {e}")))
        }
        None => {
            let mut conn = app
                .get_postgres_connection_pool()
                .acquire()
                .await
                .map_err(|e| OxyError::Database(format!("open an advisory lock session: {e}")))?;
            // From here on, dropping it closes it: a lock taken on it can never
            // go back to the pool.
            conn.close_on_drop();
            Ok(Session::Pooled(conn))
        }
    }
}

/// Rename a pooled session that now holds a lock, so `pg_stat_activity` says
/// what it is. Nothing leaks: the session is closed, never returned. A direct
/// session was named when it connected.
async fn name_the_session(session: &mut Session) {
    let (Session::Pooled(conn), Some(name)) = (session, lock_application_name()) else {
        return;
    };
    let _ = sqlx::query("SELECT set_config('application_name', $1, false)")
        .bind(name)
        .execute(&mut **conn)
        .await;
}

#[cfg(test)]
#[path = "session_lock_tests.rs"]
mod tests;
