//! One-shot transactions that reuse a physical connection, for one owner's
//! lifetime: a function invocation's `ctx.oltp.{query,exec}`.
//!
//! [`TxSessionCache::begin`] hands out the same [`PgTransaction`]
//! `PostgresConnector::begin_transaction` does — `BEGIN; SET LOCAL …`, one
//! transaction, ended by `COMMIT` or `ROLLBACK` — but on a connection the cache
//! kept from an earlier transaction to the same target when it has one, so
//! only the first transaction pays the TCP + TLS + auth handshake. The
//! connection is all that is reused: every transaction is still its own.
//!
//! - **Keyed by the exact target.** A [`SessionTarget`] is parsed from one DSN
//!   and the verify-TLS flag, and a kept connection only ever goes to a
//!   transaction whose pair is byte-identical: host, port, database, role,
//!   password, `sslmode` and every startup option (the writer's `search_path`,
//!   a held session's `default_transaction_read_only`).
//! - **Exclusive while in use.** A connection leaves the cache for one
//!   transaction and comes back only when that transaction has ended. A
//!   transaction begun meanwhile finds none idle and opens its own, exactly as
//!   every transaction did before this cache: two transactions never share a
//!   connection, and none waits for another. At most one idle connection is
//!   kept per target; a second one coming back is closed.
//! - **Back only when clean.** A connection comes back only when its
//!   transaction ended through our own `COMMIT` or `ROLLBACK` succeeding, no
//!   statement in it failed or was dropped mid-flight (`poisoned`), and no
//!   cancel was sent on it (`abandoned`: a late cancel hits whatever the
//!   backend runs next). Anything else — an error, a timeout, a dropped handle
//!   — closes the connection as before, and the next transaction opens a new
//!   one.
//! - **Reset before it is kept.** What one transaction's statement leaves on
//!   the session must not reach the next one's, so the `COMMIT`/`ROLLBACK` that
//!   ends a reusable transaction carries [`RESET_SQL`] in the same round trip:
//!   `DISCARD ALL` less `DEALLOCATE ALL` (which would drop the type-lookup
//!   statements `tokio-postgres` keeps prepared on the connection), then a
//!   count of the prepared statements: any the app `PREPARE`d, or fewer of the
//!   driver's than it held after the last reset (the app ran `DEALLOCATE`),
//!   and the connection is closed rather than kept. Parameters return to the
//!   values the connection started with, the DSN's `search_path` included;
//!   role and session authorization to the login role; cursors, `LISTEN`s,
//!   session advisory locks, temporary objects, cached plans and sequence
//!   state are gone. All of it runs in the same round trip as the end, so
//!   nothing an app's statement holds outlives that statement, as when its
//!   connection closed. A reset that fails closes the connection; the
//!   transaction it followed is still reported as it ended.
//! - **Checked when taken.** A kept connection the server or a proxy closed
//!   while idle fails its `BEGIN`; nothing of the caller's has been sent then,
//!   so the transaction opens on a new connection instead.
//! - **Closed with its owner.** [`TxSessionCache::close`], or dropping the
//!   cache, closes every idle connection, and a transaction ending after that
//!   closes its own.
//!
//! **Not reset** (no command reaches them): a custom setting a statement
//! created reads `''` rather than `NULL` afterwards (Postgres keeps the name;
//! the platform's own readers `NULLIF` it to the same thing), the backend's
//! pid and its temporary schema's oid, a library `LOAD`ed from the server's
//! plugin directory, and state an extension keeps per backend. The same app,
//! writer role and target in all of it. A `DEALLOCATE` the count cannot see —
//! run from a function in the same statement that first needed a type lookup —
//! fails the next statement that needs one, and that connection is closed.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use agentic_core::hub_task::spawn_with_hub;
use futures::TryStreamExt;
use tokio_postgres::{Client, SimpleQueryMessage, SimpleQueryRow};

use super::PgTransaction;
use crate::connector::ConnectorError;
use crate::pg_error::pg_query_failed;
use crate::transaction::SqlTransaction;

/// What the end of a reusable transaction carries, after its `COMMIT` or
/// `ROLLBACK`: `DISCARD ALL` in parts (it may not run in a multi-statement
/// message), without its `DEALLOCATE ALL`, then the count of statements the
/// app `PREPARE`d ([`PREPARED_COLUMN`]) and of those the driver did. Every
/// command is one Postgres allows in a read-only transaction, so a held
/// session's reset runs too. Schema-qualified, so a `search_path` the app
/// chose resolves nothing here. Its statements run bounded by the same
/// timeouts a transaction's do (`STATEMENT_TIMEOUT_MS`), set once `RESET ALL`
/// has run; one that times out leaves the connection to be closed.
pub(super) const RESET_SQL: &str = "CLOSE ALL; \
     SET SESSION AUTHORIZATION DEFAULT; \
     RESET ROLE; \
     RESET ALL; \
     SET LOCAL statement_timeout = 30000; \
     SET LOCAL lock_timeout = 30000; \
     UNLISTEN *; \
     SELECT pg_catalog.pg_advisory_unlock_all(); \
     DISCARD PLANS; \
     DISCARD TEMP; \
     DISCARD SEQUENCES; \
     SELECT pg_catalog.count(*) FILTER (WHERE from_sql) AS oxy_app_prepared, \
     pg_catalog.count(*) FILTER (WHERE NOT from_sql) AS oxy_driver_prepared \
     FROM pg_catalog.pg_prepared_statements";

/// The first column of [`RESET_SQL`]'s last statement.
const PREPARED_COLUMN: &str = "oxy_app_prepared";

/// Parse `dsn` as `PostgresConnector::from_dsn` does: a full libpq DSN, so
/// `options=-csearch_path=…` is carried through.
pub(crate) fn parse_dsn(
    dsn: &str,
    verify_tls: bool,
) -> Result<tokio_postgres::Config, ConnectorError> {
    let config: tokio_postgres::Config = dsn
        .parse()
        .map_err(|e| ConnectorError::ConnectionError(format!("invalid OLTP writer DSN: {e}")))?;
    // If we intend to verify, the DSN must have carried `sslmode=require`
    // (→ `SslMode::Require`). Landing on `Prefer` means the DSN lost its
    // sslmode and would connect plaintext despite `verify_tls` — the exact
    // pairing `from_dsn` exists to keep, so pin it in debug builds.
    debug_assert!(
        !verify_tls || config.get_ssl_mode() == tokio_postgres::config::SslMode::Require,
        "from_dsn: verify_tls=true but sslmode resolved to {:?}, not Require — \
         the DSN lost its sslmode",
        config.get_ssl_mode()
    );
    Ok(config)
}

/// An open connection and the task driving it. Dropping it aborts the task,
/// which closes the socket: Postgres then rolls back anything still open on
/// it (`postgres_tx`'s module docs).
pub(crate) struct PgSession {
    pub(super) client: Client,
    driver: tokio::task::JoinHandle<()>,
    /// How many statements the driver had prepared on the connection at its
    /// last reset: the type lookups `tokio-postgres` keeps for its lifetime.
    driver_statements: i64,
}

impl PgSession {
    /// Open a connection to `config`, with the TLS posture `verify_tls` names.
    pub(super) async fn connect(
        config: &tokio_postgres::Config,
        verify_tls: bool,
    ) -> Result<Self, ConnectorError> {
        // `pg_connect`, not `config.connect`: tokio-postgres keeps only the
        // last address's error, which hid a server refusal behind an IPv6
        // `Network is unreachable`. The `connect failed:` prefix is pinned.
        let (client, connection) =
            crate::pg_connect::connect(config, crate::postgres::tls_connector(verify_tls))
                .await
                .map_err(|message| {
                    ConnectorError::ConnectionError(format!("connect failed: {message}"))
                })?;
        let driver = spawn_with_hub(async move {
            if let Err(e) = connection.await {
                tracing::debug!("transaction connection closed: {e}");
            }
        });
        Ok(Self {
            client,
            driver,
            driver_statements: 0,
        })
    }
}

impl Drop for PgSession {
    fn drop(&mut self) {
        self.driver.abort();
    }
}

/// Where a reused connection may go: the DSN it was opened with and whether
/// the peer's certificate is checked, parsed once. Holds a credential, so it
/// is not `Debug`.
pub struct SessionTarget {
    key: SessionKey,
    config: tokio_postgres::Config,
}

impl SessionTarget {
    /// The target `dsn` names, verifying the peer's certificate when
    /// `verify_tls` (see `PostgresConnector::from_dsn`).
    pub fn from_dsn(dsn: &str, verify_tls: bool) -> Result<Self, ConnectorError> {
        Ok(Self {
            config: parse_dsn(dsn, verify_tls)?,
            key: SessionKey {
                dsn: dsn.to_string(),
                verify_tls,
            },
        })
    }
}

/// What a kept connection is filed under: exactly what it was opened with.
#[derive(Clone, PartialEq, Eq, Hash)]
struct SessionKey {
    dsn: String,
    verify_tls: bool,
}

/// Where a transaction's connection goes back to when it ends clean. Weak, so
/// a transaction outliving its cache closes its connection.
pub(super) struct Home {
    cache: Weak<TxSessionCache>,
    key: SessionKey,
}

impl Home {
    pub(super) fn put_back(self, session: PgSession) {
        if let Some(cache) = self.cache.upgrade() {
            cache.keep(self.key, session);
        }
    }
}

/// The idle connections one owner's one-shot transactions reuse, at most one
/// per target. See the module docs.
#[derive(Default)]
pub struct TxSessionCache {
    state: Mutex<CacheState>,
    opened: AtomicU64,
}

#[derive(Default)]
struct CacheState {
    closed: bool,
    idle: HashMap<SessionKey, PgSession>,
}

impl TxSessionCache {
    /// Open a one-shot transaction to `target`: on the connection kept for it
    /// when there is one and it is idle, else on a new one.
    pub async fn begin(
        self: &Arc<Self>,
        target: &SessionTarget,
    ) -> Result<Box<dyn SqlTransaction>, ConnectorError> {
        let verify_tls = target.key.verify_tls;
        if let Some(session) = self.take(&target.key) {
            match PgTransaction::open(session, verify_tls, Some(self.home(target))).await {
                Ok(tx) => return Ok(Box::new(tx)),
                // Closed while idle, by the server or a proxy. Nothing of the
                // caller's was sent: open a new connection instead.
                Err(e) => tracing::debug!("a kept transaction connection could not begin: {e}"),
            }
        }
        let session = PgSession::connect(&target.config, verify_tls).await?;
        self.opened.fetch_add(1, Ordering::Relaxed);
        let tx = PgTransaction::open(session, verify_tls, Some(self.home(target))).await?;
        Ok(Box::new(tx))
    }

    /// Close every idle connection, and every one that comes back from now on.
    pub fn close(&self) {
        let idle = {
            let mut state = self.lock();
            state.closed = true;
            std::mem::take(&mut state.idle)
        };
        drop(idle);
    }

    /// How many connections [`Self::begin`] has opened.
    pub fn opened(&self) -> u64 {
        self.opened.load(Ordering::Relaxed)
    }

    fn home(self: &Arc<Self>, target: &SessionTarget) -> Home {
        Home {
            cache: Arc::downgrade(self),
            key: target.key.clone(),
        }
    }

    /// The idle connection kept for `key`, unless the cache is closed or the
    /// connection already is.
    fn take(&self, key: &SessionKey) -> Option<PgSession> {
        let session = {
            let mut state = self.lock();
            if state.closed {
                return None;
            }
            state.idle.remove(key)?
        };
        (!session.client.is_closed()).then_some(session)
    }

    /// Keep `session` for `key`, or close it: the cache is closed, or already
    /// keeps one for `key`.
    fn keep(&self, key: SessionKey, session: PgSession) {
        let refused = {
            let mut state = self.lock();
            if state.closed || state.idle.contains_key(&key) {
                Some(session)
            } else {
                state.idle.insert(key, session);
                None
            }
        };
        drop(refused);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CacheState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// How the end of a reusable transaction went.
pub(super) enum Ended {
    /// `COMMIT`/`ROLLBACK` itself failed: that error is the transaction's
    /// outcome, and the connection is closed.
    Failed(ConnectorError),
    /// It ended, and the session is reset: keep the connection.
    Clean,
    /// It ended, but the reset failed or found statements the app prepared:
    /// close the connection.
    Dirty,
}

/// Send `end` (`COMMIT` or `ROLLBACK`) and [`RESET_SQL`] as one message. The
/// first statement's completion is the transaction's: an error before it is
/// the transaction's failure, one after it only the reset's.
pub(super) async fn end_and_reset(session: &mut PgSession, end: &str) -> Ended {
    let failed = |e: &tokio_postgres::Error| {
        Ended::Failed(ConnectorError::QueryFailed(pg_query_failed(end, e)))
    };
    let stream = match session
        .client
        .simple_query_raw(&format!("{end}; {RESET_SQL}"))
        .await
    {
        Ok(stream) => stream,
        Err(e) => return failed(&e),
    };
    futures::pin_mut!(stream);
    let mut ended = false;
    let mut counts = None;
    loop {
        match stream.try_next().await {
            Ok(Some(SimpleQueryMessage::CommandComplete(_))) => ended = true,
            Ok(Some(SimpleQueryMessage::Row(row))) => {
                if row.columns().first().map(|c| c.name()) == Some(PREPARED_COLUMN) {
                    counts = Some((count(&row, 0), count(&row, 1)));
                }
            }
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(e) if !ended => return failed(&e),
            Err(e) => {
                tracing::debug!("resetting a transaction connection failed: {e}");
                return Ended::Dirty;
            }
        }
    }
    if !ended {
        return Ended::Failed(ConnectorError::query_failed(
            end,
            "the server reported no completion".to_string(),
        ));
    }
    match counts {
        // None the app prepared, and none of the driver's gone.
        Some((Some(0), Some(driver))) if driver >= session.driver_statements => {
            session.driver_statements = driver;
            // Types a statement created or altered are looked up afresh.
            session.client.clear_type_cache();
            Ended::Clean
        }
        _ => Ended::Dirty,
    }
}

/// Column `i` of a count row, as a number.
fn count(row: &SimpleQueryRow, i: usize) -> Option<i64> {
    row.try_get(i).ok().flatten()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::RESET_SQL;
    use crate::postgres_tx::STATEMENT_TIMEOUT_MS;

    /// The reset's own bound is a transaction's, and is set after the
    /// `RESET ALL` that would clear it.
    #[test]
    fn the_reset_is_bounded_like_a_transaction() {
        let bound = format!("SET LOCAL statement_timeout = {STATEMENT_TIMEOUT_MS};");
        let at = RESET_SQL
            .find(&bound)
            .expect("the reset sets its statement timeout");
        let lock = format!("SET LOCAL lock_timeout = {STATEMENT_TIMEOUT_MS};");
        assert!(RESET_SQL.contains(&lock), "{RESET_SQL}");
        assert!(RESET_SQL.find("RESET ALL;").expect("RESET ALL") < at);
    }
}
