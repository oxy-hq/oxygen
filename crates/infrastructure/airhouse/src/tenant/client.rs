//! Persistent, **per-tenant** Airhouse clients (first written for the camera
//! fleet, now shared by every system-purpose tenant writer).
//!
//! # Why this exists
//!
//! Airhouse speaks the Postgres wire protocol but backs **every** accepted
//! connection with its own server-side DuckDB session — a fresh in-memory
//! DuckDB instance, the DuckLake / h3 / spatial extensions, and an `ATTACH`
//! of the tenant's catalog (see `airhouse-server/src/session.rs`). That
//! per-connection session is not cheap and is not reused server-side.
//!
//! The previous edge-ingest path opened a brand-new `tokio_postgres::Client`
//! on every `write_*` call and dropped it immediately. A fleet of edge boxes
//! POSTing health every few seconds therefore churned ~hundreds of fresh
//! DuckDB sessions per minute against a single tenant, which OOM'd Airhouse.
//!
//! # What this does
//!
//! Keep **one** long-lived `tokio_postgres::Client` per
//! `(workspace_id, role, purpose)` — i.e. per tenant + access pattern —
//! behind a background reconnect driver (a pattern originally shared with the
//! since-removed airhouse observability backend). The first write per tenant opens the
//! connection; every subsequent write reuses it, so session churn collapses
//! from N-per-minute to ~1-per-tenant. A dropped connection is re-established
//! in the background with exponential backoff, **re-minting** the ephemeral
//! credential through the SA broker on each attempt.
//!
//! # A connection outlives its credential only once it has been used
//!
//! Airhouse checks the password at connect and looks up the credential's role
//! on the session's FIRST statement, then keeps that role for the session's
//! life. So a connection that has run a statement outlives its credential, and
//! one that has not does not: opened (or reopened by the driver) and left idle
//! past the TTL, its first statement is refused and the session closed.
//! [`TenantClient::simple_query`] answers that by waiting for the driver's
//! reconnect, which mints a new credential, and running the statement there.
//!
//! Not by running a statement after every connect: the first one also builds
//! the DuckDB session, so a data plane restart would have every tenant's client
//! build one at the same moment, whether or not anyone needs it.
//!
//! # Liveness
//!
//! Reuse is only safe while the handle's reconnect driver is running — it is
//! the driver, not the cached `Client`, that heals a dropped connection. Each
//! handle therefore carries an `alive` flag cleared by the driver task's
//! [`AliveGuard`] on *any* exit, and [`tenant_client`] evicts a handle whose
//! driver is gone instead of serving it. Without that check a driverless
//! handle stayed cached for the process's lifetime and failed every query with
//! `connection closed` while never attempting to reconnect.
//!
//! # Closing
//!
//! A client is closed once it is idle or old ([`retire`]), so that it does not
//! keep an Airhouse instance in memory past that instance's own lifetime.

mod retire;

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use tokio::sync::{Mutex, OnceCell, watch};
use tokio::task::AbortHandle;
use tokio_postgres::{Client, NoTls, SimpleQueryMessage};
use tokio_postgres_rustls::MakeRustlsConnect;
use uuid::Uuid;

use crate::{AirhouseConfig, SystemPurpose, UserRole};

use super::AirhouseError;

/// A boxed connection-driver future (the TLS stream type is erased so the
/// same `loop` can drive a `NoTls` or rustls connection across reconnects).
type BoxConn = Pin<Box<dyn Future<Output = Result<(), tokio_postgres::Error>> + Send + 'static>>;

/// Async callback returning a fresh `(user, password, database)` triple.
/// Invoked once at construction and again on every reconnect so the
/// SA-broker-minted ephemeral credential is transparently refreshed.
type CredFn = Arc<
    dyn Fn()
            -> Pin<Box<dyn Future<Output = Result<(String, String, String), AirhouseError>> + Send>>
        + Send
        + Sync,
>;

/// A persistent pgwire client to one Airhouse tenant, transparently
/// reconnected on drop. Cloneable handle (`Arc`) shared by all callers for
/// the same `(workspace, role, purpose)`.
pub struct TenantClient {
    /// Replaced by the reconnect driver, which holds the sender. Borrowed only
    /// to clone the inner `Arc<Client>`, so concurrent queries on the same
    /// tenant do not serialize on it.
    client: watch::Receiver<Arc<Client>>,
    /// Cleared when the reconnect driver task ends, for **any** reason —
    /// give-up bound, panic, or the runtime dropping the task. It is the
    /// driver, not the inner `Client`, that makes this handle usable: while
    /// the driver lives it swaps a fresh `Client` in after every drop, so a
    /// momentarily-closed inner client is NOT dead. Once the driver is gone
    /// nothing will ever reconnect, and every query on this handle fails with
    /// `connection closed` forever — see [`is_live`](Self::is_live).
    alive: Arc<AtomicBool>,
    /// Aborted when this handle drops. The driver holds the inner `Client`, so
    /// nothing else would ever end it or close the connection.
    driver: AbortHandle,
    usage: retire::Usage,
}

impl Drop for TenantClient {
    fn drop(&mut self) {
        self.driver.abort();
    }
}

impl std::fmt::Debug for TenantClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TenantClient").finish_non_exhaustive()
    }
}

impl TenantClient {
    /// Run a simple-query against the live connection.
    ///
    /// Signature matches [`tokio_postgres::Client::simple_query`] so existing
    /// call sites (`client.simple_query(&sql).await`) compile unchanged. If
    /// the connection is mid-reconnect the call surfaces the driver error;
    /// the caller retries on its next tick and the background driver will
    /// have re-established the connection by then.
    ///
    /// One error is handled here: the session's credential expired before its
    /// first statement (see the module docs). The refused statement never ran,
    /// so running it once more on the next connection is safe for a write too.
    pub async fn simple_query(
        &self,
        sql: &str,
    ) -> Result<Vec<SimpleQueryMessage>, tokio_postgres::Error> {
        let client = Arc::clone(&self.client.borrow());
        let refused = match client.simple_query(sql).await {
            Err(e) if is_role_refusal(&e) => e,
            answered => return answered,
        };
        match self.client_after(&client).await {
            Some(next) => next.simple_query(sql).await,
            None => Err(refused),
        }
    }

    /// The client the driver connects to replace `old`, or `None` when there is
    /// none within one connect's bound (or ever: the driver has ended).
    async fn client_after(&self, old: &Arc<Client>) -> Option<Arc<Client>> {
        let mut client = self.client.clone();
        let replaced = client.wait_for(|current| !Arc::ptr_eq(current, old));
        let next = tokio::time::timeout(super::connect_timeout(), replaced).await;
        next.ok()?.ok().map(|current| Arc::clone(&current))
    }

    /// True while this handle's reconnect driver is still running. Cheap,
    /// non-blocking, no round-trip — safe to call on every checkout.
    ///
    /// Deliberately tracks the *driver*, not `Client::is_closed()`: a driver
    /// that is mid-reconnect holds a closed inner client for a moment, and
    /// treating that as dead would evict a perfectly good entry and spawn a
    /// second driver for the same tenant (which the registry exists to
    /// prevent).
    pub fn is_live(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }
}

/// Whether Airhouse closed the session because its credential has no role any
/// more: it expired, or was revoked, between the connect and the first
/// statement. Told by the message, as the SQLSTATE is the generic `XX000`
/// (`role_refused_error` in airhouse-server's `server.rs`).
fn is_role_refusal(e: &tokio_postgres::Error) -> bool {
    e.as_db_error()
        .is_some_and(|db| db.message().contains("refusing to authorize user"))
}

/// Which airhouse DP pool a client connects to.
///
/// The DP fleet is split: a serving/ingest pool on `AIRHOUSE_WIRE_HOST` and an
/// optional analytics pool on `AIRHOUSE_ANALYTICS_WIRE_HOST`, fronted by
/// separate HAProxy backends (`dp` / `dp-analytics`) over separate pods. The
/// split exists so heavy OLAP can't contend with latency-sensitive ingest —
/// and, just as importantly, so one side failing doesn't take the other with
/// it: each DP has its own circuit breaker, and a write-path fault trips only
/// the pool it happens on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pool {
    /// The serving/ingest DP. Edge writes belong here — they're small, hot, and
    /// what that pool is sized for.
    Serving,
    /// The analytics DP, when `AIRHOUSE_ANALYTICS_WIRE_HOST` is set; otherwise
    /// falls back to serving, so deployments without a separate pool are
    /// unaffected.
    Analytics,
}

impl Pool {
    /// Resolve to a concrete `(host, port)`, falling back to the serving
    /// endpoint when no analytics pool is configured.
    fn endpoint(self, cfg: &crate::AirhouseRuntimeConfig) -> (String, u16) {
        self.resolve(cfg, crate::analytics_wire_endpoint())
    }

    /// The routing decision, with the analytics endpoint injected rather than
    /// read from the environment — `set_var` is not thread-safe, so a test that
    /// reached for the env would race every other test in the binary that reads
    /// it.
    fn resolve(
        self,
        cfg: &crate::AirhouseRuntimeConfig,
        analytics: Option<crate::WireEndpoint>,
    ) -> (String, u16) {
        let serving = || (cfg.wire_host.clone(), cfg.wire_port);
        match self {
            Pool::Serving => serving(),
            Pool::Analytics => analytics.map_or_else(serving, |e| (e.host, e.port)),
        }
    }
}

// ── Per-tenant registry ─────────────────────────────────────────────────────

/// Key: one persistent connection per tenant **and** access pattern. Reader
/// vs Writer vs Admin connect with different minted credentials, and the
/// `purpose` segments the airhouse audit log, so they must not share a
/// connection.
///
/// `purpose` also keeps the pools apart: reads and writes already carry
/// distinct purposes, so a client on the analytics pool can never be handed to
/// a caller that wanted the serving pool.
type Key = (Uuid, UserRole, &'static str);

/// Per-key lazily-initialised client cell. The `OnceCell` single-flights the
/// first connect per key without holding the outer lock across the network
/// round-trip.
type Cell = Arc<OnceCell<Arc<TenantClient>>>;

/// Map of key → client cell. Guarantees we never spawn two perpetual
/// reconnect drivers for the same tenant (a duplicate driver would leak a
/// connection for the whole process lifetime).
fn registry() -> &'static Mutex<HashMap<Key, Cell>> {
    static R: OnceLock<Mutex<HashMap<Key, Cell>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Get (or lazily open) the persistent client for a tenant + access pattern.
///
/// `ttl` is the lifetime of each minted credential. It does not bound the
/// connection: one that has run a statement keeps its role past the TTL, and
/// one that has not is reconnected on its first (see the module docs).
pub async fn tenant_client(
    workspace_id: Uuid,
    role: UserRole,
    purpose: SystemPurpose,
    ttl: Duration,
    pool: Pool,
) -> Result<Arc<TenantClient>, AirhouseError> {
    retire::ensure_sweeper();
    let key = (workspace_id, role, purpose.as_str());
    let cell = {
        let mut guard = registry().lock().await;
        // Drop a cached entry whose driver is gone before handing it out.
        // `OnceCell` caches the first successful connect forever, so without
        // this a handle orphaned by a dead driver is returned to every future
        // caller and fails every query with `connection closed` until the
        // process restarts — no reconnect is ever attempted, because the only
        // thing that reconnects is the task that died. (Prod 2026-07-16: the
        // cameras ingest and `/cameras/health-summary` wedged this way for
        // hours against a healthy DP.) Safe against the mid-reconnect race:
        // `is_live` tracks the driver, not the inner client.
        if guard
            .get(&key)
            .and_then(|cell| cell.get())
            .is_some_and(|client| !client.is_live())
        {
            tracing::warn!(
                "cameras airhouse: cached tenant client has no live driver; \
                 evicting so the next connect rebuilds it"
            );
            guard.remove(&key);
        }
        // A client in constant use is never idle, so its age is checked here
        // too. Callers that still hold the old one finish on it.
        if guard
            .get(&key)
            .and_then(|cell| cell.get())
            .is_some_and(|client| client.usage.is_too_old())
        {
            guard.remove(&key);
        }
        guard
            .entry(key)
            .or_insert_with(|| Arc::new(OnceCell::new()))
            .clone()
    };
    // On error the cell stays uninitialised, so the next caller retries the
    // connect rather than caching a permanent failure.
    let client = cell
        .get_or_try_init(|| async {
            TenantClient::connect(workspace_id, role, purpose, ttl, pool)
                .await
                .map(Arc::new)
        })
        .await?;
    client.usage.touch();
    Ok(Arc::clone(client))
}

impl TenantClient {
    async fn connect(
        workspace_id: Uuid,
        role: UserRole,
        purpose: SystemPurpose,
        ttl: Duration,
        pool: Pool,
    ) -> Result<Self, AirhouseError> {
        let cfg = match AirhouseConfig::from_env() {
            AirhouseConfig::Enabled(c) => c,
            _ => return Err(AirhouseError::Disabled),
        };
        // Captured for the driver's lifetime, so reconnects stay on the pool
        // this client was opened against.
        let (host, port) = pool.endpoint(&cfg);
        Self::open(Endpoint {
            host,
            port,
            insecure: insecure_from_env(),
            get_credentials: make_cred_fn(workspace_id, role, purpose, ttl),
        })
        .await
    }

    /// Connect to `endpoint` and hand the connection to its reconnect driver.
    async fn open(endpoint: Endpoint) -> Result<Self, AirhouseError> {
        let (conn, client) = endpoint.connect().await?;
        let (client_tx, client) = watch::channel(Arc::new(client));
        let alive = Arc::new(AtomicBool::new(true));
        let driver = spawn_driver(DriverCtx {
            conn,
            client_tx,
            alive: Arc::clone(&alive),
            endpoint,
            max_reconnect_attempts: super::max_reconnect_attempts(),
        });
        Ok(Self {
            client,
            alive,
            driver,
            usage: retire::Usage::new(),
        })
    }
}

/// Where a client connects and how it signs in. The driver holds it, so a
/// reconnect goes to the same place with a newly minted credential.
struct Endpoint {
    host: String,
    port: u16,
    insecure: bool,
    get_credentials: CredFn,
}

impl Endpoint {
    async fn connect(&self) -> Result<(BoxConn, Client), AirhouseError> {
        let (user, password, database) = (self.get_credentials)().await?;
        let config = make_pg_config(&self.host, self.port, &user, &password, &database);
        let (client, conn) = try_connect(&config, self.insecure)
            .await
            .map_err(|e| AirhouseError::Connect(e.text()))?;
        Ok((conn, client))
    }
}

// ── Credential refresh ──────────────────────────────────────────────────────

/// Build a [`CredFn`] that mints a fresh ephemeral credential via the SA
/// broker for this `(workspace, role, purpose)`. The broker caches mints by
/// the same tuple, so steady-state calls are cheap; a reconnect after a long
/// idle period re-mints transparently.
fn make_cred_fn(
    workspace_id: Uuid,
    role: UserRole,
    purpose: SystemPurpose,
    ttl: Duration,
) -> CredFn {
    Arc::new(move || {
        Box::pin(async move {
            let broker = crate::token_broker().ok_or(AirhouseError::Disabled)?;
            let cred = broker
                .mint_for_system(workspace_id, purpose, role, ttl)
                .await
                .map_err(|e| AirhouseError::Mint(e.to_string()))?;
            Ok((cred.username, cred.password, cred.tenant))
        })
    })
}

// ── Reconnect driver ────────────────────────────────────────────────────────

/// A connection that stays up at least this long is considered healthy and
/// resets the give-up counter. One that drops sooner counts as a "flap" — the
/// connect succeeded but the server tore the session down almost immediately —
/// which is bounded just like a connect failure. An ingest connection is reused
/// and stays open for minutes/hours (idle TCP doesn't drop), so a sub-30s drop
/// is abnormal.
const MIN_STABLE_UPTIME: Duration = Duration::from_secs(30);

/// Everything the background driver needs. Grouped into a struct so the spawn
/// call stays under clippy's argument-count limit.
struct DriverCtx {
    conn: BoxConn,
    client_tx: watch::Sender<Arc<Client>>,
    /// Cleared via [`AliveGuard`] when this driver task ends.
    alive: Arc<AtomicBool>,
    endpoint: Endpoint,
    /// Consecutive unhealthy reconnect cycles (connect/auth failures **or**
    /// rapid flaps) tolerated before the driver gives up and evicts the tenant;
    /// `0` means retry forever. Reset whenever a connection stays up past
    /// [`MIN_STABLE_UPTIME`].
    max_reconnect_attempts: u32,
}

/// Give up if `failures` has reached the bound. Returns `true` when the caller
/// should stop the driver. Shared by the flap path and the connect-failure path
/// so the give-up policy lives in one place.
///
/// Eviction is *not* done here. Returning `true` drops the driver's
/// [`AliveGuard`], which clears the handle's `alive` flag; the next
/// [`tenant_client`] checkout sees the dead handle and rebuilds it. Removing
/// the entry by key from here would race that rebuild and could evict a
/// freshly-connected replacement.
fn give_up_if_exhausted(max: u32, failures: u32, reason: &str) -> bool {
    if max == 0 || failures < max {
        return false;
    }
    tracing::warn!(
        "cameras airhouse giving up after {failures} {reason}; \
         tenant connection will be re-established on next use"
    );
    true
}

/// Clears a [`TenantClient`]'s `alive` flag when the driver task ends for
/// **any** reason — the give-up bound, a panic, or the runtime dropping the
/// task during shutdown. This is what makes a driverless handle detectable:
/// the panic/abort paths never run the normal give-up code, and previously
/// left the registry caching a handle nothing would ever reconnect.
struct AliveGuard(Arc<AtomicBool>);

impl Drop for AliveGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Drive the pgwire connection future and reconnect with exponential backoff
/// when it ends. A single spawned task owns the whole lifecycle; the inner loop
/// handles every reconnect attempt so no task is spawned per reconnect. Adds a give-up bound so a
/// deprovisioned / long-dead tenant doesn't keep a reconnect task (and its log
/// spam) and a server-side DuckDB session alive forever. The bound trips on
/// **both** repeated connect/auth failures (can't connect at all) **and**
/// repeated flaps (connect succeeds but the session drops within
/// [`MIN_STABLE_UPTIME`]); either way the handle is marked dead and the next
/// request re-establishes lazily. A connection that stays up resets the count.
fn spawn_driver(ctx: DriverCtx) -> AbortHandle {
    let DriverCtx {
        mut conn,
        client_tx,
        alive,
        endpoint,
        max_reconnect_attempts,
    } = ctx;
    tokio::spawn(async move {
        // Marks the handle dead however this task ends — including a panic or
        // an abort, which skip every `return` below.
        let _alive_guard = AliveGuard(alive);
        let mut connected_at = Instant::now();
        let mut failures: u32 = 0;
        'session: loop {
            match conn.await {
                Err(e) => tracing::warn!("cameras airhouse connection dropped: {e}"),
                Ok(()) => {
                    tracing::info!("cameras airhouse connection closed cleanly; reconnecting")
                }
            }

            // A connection that stayed up is healthy → reset. One that dropped
            // almost immediately is flapping → count it toward the give-up bound
            // (otherwise a server tearing sessions down on connect would churn
            // forever, reintroducing the very session churn this module fixes).
            if connected_at.elapsed() >= MIN_STABLE_UPTIME {
                failures = 0;
            } else {
                failures += 1;
                if give_up_if_exhausted(max_reconnect_attempts, failures, "rapid reconnect flaps") {
                    return;
                }
            }

            let mut delay = Duration::from_millis(200);
            loop {
                tokio::time::sleep(delay).await;

                // On success, reassign `conn` + `connected_at` and
                // `continue 'session` adjacently so the borrow checker can prove
                // `conn` is live at the outer loop's next `conn.await`.
                match endpoint.connect().await {
                    Ok((new_conn, new_client)) => {
                        client_tx.send_replace(Arc::new(new_client));
                        tracing::info!("cameras airhouse reconnected");
                        conn = new_conn;
                        connected_at = Instant::now();
                        continue 'session; // drive the new connection
                    }
                    Err(e) => {
                        tracing::warn!(
                            "cameras airhouse reconnect failed: {e}, retrying in {delay:?}"
                        );
                    }
                }

                // Reached only on a failed attempt (success `continue`s above).
                failures += 1;
                if give_up_if_exhausted(max_reconnect_attempts, failures, "reconnect failures") {
                    return;
                }
                delay = (delay * 2).min(Duration::from_secs(30));
            }
        }
    })
    .abort_handle()
}

// ── Low-level connection helpers ────────────────────────────────────────────

pub(super) fn make_pg_config(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
    database: &str,
) -> tokio_postgres::Config {
    let mut cfg = tokio_postgres::Config::new();
    cfg.host(host);
    cfg.port(port);
    cfg.user(user);
    cfg.password(password);
    cfg.dbname(database);
    cfg
}

#[derive(Debug, thiserror::Error)]
pub(super) enum ConnectError {
    #[error(transparent)]
    Pg(#[from] tokio_postgres::Error),
    #[error("connect timed out after {0:?} (TCP, TLS and pgwire startup together)")]
    TimedOut(Duration),
}

impl ConnectError {
    /// The text [`AirhouseError::Connect`] carries: the server's own message
    /// for a pgwire error, as everywhere else in this module.
    pub(super) fn text(&self) -> String {
        match self {
            Self::Pg(e) => super::pg_error_text(e),
            Self::TimedOut(_) => self.to_string(),
        }
    }
}

/// One connect attempt, bounded end to end by [`super::connect_timeout`].
/// Every caller needs the bound: the reconnect driver (a hung attempt keeps a
/// closed client cached behind a live handle), the first connect (it runs
/// inside the registry's `OnceCell`, so every request for the tenant queues
/// behind it), and the one-shot path.
pub(super) async fn try_connect(
    config: &tokio_postgres::Config,
    insecure: bool,
) -> Result<(Client, BoxConn), ConnectError> {
    try_connect_within(config, insecure, super::connect_timeout()).await
}

async fn try_connect_within(
    config: &tokio_postgres::Config,
    insecure: bool,
    limit: Duration,
) -> Result<(Client, BoxConn), ConnectError> {
    let attempt = async {
        if insecure {
            let (c, conn) = config.connect(NoTls).await?;
            Ok::<_, tokio_postgres::Error>((c, Box::pin(conn) as BoxConn))
        } else {
            let (c, conn) = config.connect(tls_connector()).await?;
            Ok((c, Box::pin(conn) as BoxConn))
        }
    };
    let started = Instant::now();
    match tokio::time::timeout(limit, attempt).await {
        Ok(result) => {
            let connected = result?;
            // The bound is chosen, not measured. A connect that succeeds but
            // takes over half of it is the warning that the bound is about to
            // fail EVERY connect at once (a loaded DP building cold sessions),
            // which would otherwise first show up as timeouts that read like a
            // network fault.
            let took = started.elapsed();
            if took > limit / 2 {
                tracing::warn!(
                    "cameras airhouse connect took {took:?}, over half the {limit:?} bound \
                     (OXY_CAMERAS_AIRHOUSE_CONNECT_TIMEOUT_SECS)"
                );
            }
            Ok(connected)
        }
        Err(_) => Err(ConnectError::TimedOut(limit)),
    }
}

/// TLS on by default; opt out with `OXY_AIRHOUSE_OBS_INSECURE` for
/// localhost / trusted-network deployments. Shares the env var with the
/// observability backend so operators flip one switch.
pub(super) fn insecure_from_env() -> bool {
    std::env::var("OXY_AIRHOUSE_OBS_INSECURE")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(false)
}

pub(super) fn tls_connector() -> MakeRustlsConnect {
    static TLS: OnceLock<MakeRustlsConnect> = OnceLock::new();
    TLS.get_or_init(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let cfg = rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        MakeRustlsConnect::new(cfg)
    })
    .clone()
}

#[cfg(test)]
mod role_refusal_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// A peer that accepts TCP and then never speaks is what HAProxy looks
    /// like while it holds a session for a backend that has gone. The attempt
    /// must fail within the bound, so the driver counts a failure and retries,
    /// rather than hanging until HAProxy's 1h `timeout server` while every
    /// write on the handle fails with `connection closed` (prod 2026-09-17).
    #[tokio::test]
    async fn connect_attempt_to_a_silent_peer_times_out() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let silent_peer = tokio::spawn(async move {
            let (_socket, _) = listener.accept().await.unwrap();
            std::future::pending::<()>().await;
        });

        let config = make_pg_config("127.0.0.1", port, "u", "p", "db");
        let limit = Duration::from_millis(200);
        let started = Instant::now();
        let result = try_connect_within(&config, true, limit).await;

        assert!(
            matches!(result, Err(ConnectError::TimedOut(d)) if d == limit),
            "expected a timeout, got {:?}",
            result.map(|_| ())
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        silent_peer.abort();
    }

    /// Why `try_connect_within` wraps the whole attempt instead of setting
    /// `Config::connect_timeout`: that option bounds only the TCP connect,
    /// which a silent peer (or HAProxy) completes at once, so the startup
    /// exchange after it still hangs. Pins the trap so nobody "simplifies"
    /// the wrapper away.
    #[tokio::test]
    async fn tokio_postgres_connect_timeout_does_not_bound_a_silent_peer() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let silent_peer = tokio::spawn(async move {
            let (_socket, _) = listener.accept().await.unwrap();
            std::future::pending::<()>().await;
        });

        // Wide margins: connect_timeout also covers the loopback TCP connect,
        // and on a contended runner a slow connect must not be what fires it.
        let mut config = make_pg_config("127.0.0.1", port, "u", "p", "db");
        config.connect_timeout(Duration::from_millis(500));
        let outcome = tokio::time::timeout(Duration::from_secs(2), config.connect(NoTls)).await;

        assert!(
            outcome.is_err(),
            "connect_timeout ended the attempt: either tokio-postgres now bounds the startup \
             exchange (then the wrapper may be removable) or the loopback connect itself took \
             over 500ms on this runner; got {:?}",
            outcome.map(|r| r.map(|_| ()))
        );
        silent_peer.abort();
    }

    #[test]
    fn give_up_bound_of_zero_retries_forever() {
        assert!(!give_up_if_exhausted(0, u32::MAX, "test"));
    }

    #[test]
    fn give_up_trips_only_once_failures_reach_the_bound() {
        assert!(!give_up_if_exhausted(3, 2, "test"));
        assert!(give_up_if_exhausted(3, 3, "test"));
    }

    /// The give-up bound is not the only way a driver dies — a panic unwinds
    /// past every `return`. The guard must still mark the handle dead, or
    /// `tenant_client` keeps serving a handle that nothing will ever
    /// reconnect, failing every query with `connection closed` until the
    /// process restarts (prod wedge, 2026-07-16).
    #[tokio::test]
    async fn driver_panic_marks_the_handle_dead() {
        let alive = Arc::new(AtomicBool::new(true));
        let held = Arc::clone(&alive);
        let driver = tokio::spawn(async move {
            let _guard = AliveGuard(held);
            panic!("driver blew up");
        });

        assert!(driver.await.is_err(), "task should have panicked");
        assert!(
            !alive.load(Ordering::Acquire),
            "a panicking driver must leave the handle marked dead"
        );
    }

    /// The handle stays usable for exactly as long as its driver holds the
    /// guard — a driver that is merely mid-reconnect must NOT read as dead, or
    /// checkout would evict it and spawn a second driver for the tenant, which
    /// the registry exists to prevent. Any exit then clears the flag, however
    /// the task unwound.
    #[test]
    fn handle_is_live_while_the_driver_holds_the_guard_and_dead_once_it_drops() {
        let alive = Arc::new(AtomicBool::new(true));
        {
            let _guard = AliveGuard(Arc::clone(&alive));
            assert!(
                alive.load(Ordering::Acquire),
                "handle must stay live while its driver runs"
            );
        }
        assert!(
            !alive.load(Ordering::Acquire),
            "handle must read dead once its driver's guard drops"
        );
    }

    fn cfg() -> crate::AirhouseRuntimeConfig {
        crate::AirhouseRuntimeConfig {
            base_url: "http://cp:8080".into(),
            admin_token: "t".into(),
            wire_host: "serving-host".into(),
            wire_port: 5445,
        }
    }

    fn analytics() -> Option<crate::WireEndpoint> {
        Some(crate::WireEndpoint {
            host: "analytics-host".into(),
            port: 5446,
        })
    }

    #[test]
    fn serving_pool_ignores_the_analytics_endpoint() {
        assert_eq!(
            Pool::Serving.resolve(&cfg(), analytics()),
            ("serving-host".to_string(), 5445),
            "edge writes must stay on the serving DP even when an analytics pool exists"
        );
    }

    #[test]
    fn analytics_pool_routes_to_the_analytics_endpoint() {
        assert_eq!(
            Pool::Analytics.resolve(&cfg(), analytics()),
            ("analytics-host".to_string(), 5446),
            "dashboard reads must route to the analytics DP"
        );
    }

    /// Deployments without a separate analytics pool must be unaffected — the
    /// read path keeps working against the serving DP exactly as before.
    #[test]
    fn analytics_pool_falls_back_to_serving_when_unconfigured() {
        assert_eq!(
            Pool::Analytics.resolve(&cfg(), None),
            ("serving-host".to_string(), 5445),
            "no analytics pool configured ⇒ fall back to serving, not fail"
        );
    }
}
