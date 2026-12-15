//! The process's one outbound HTTP client.
//!
//! Every `reqwest::Client` is its own connection pool, TLS session cache,
//! timeout policy and user agent. Before this module the workspace built one
//! at 43 sites in 32 files — many of them inside a request handler, so a TLS handshake
//! per call and no pool at all. Now there are two entry points:
//!
//! - [`client`] — the shared client, built once, for the common call: a short
//!   JSON or form exchange with an API (OAuth token exchange, a health probe,
//!   a webhook). It carries an overall [`REQUEST_TIMEOUT`].
//! - [`builder`] — the same defaults on a fresh `ClientBuilder`, for a caller
//!   that genuinely needs its own client: a different timeout, default headers,
//!   a redirect policy, a cookie jar, a DNS resolver. The caller finishes the
//!   build. **Its [`Deadline`] is a required argument**: [`Deadline::Total`] for
//!   an exchange with an API, [`Deadline::BetweenReads`] for a response that
//!   streams or runs as long as the far side takes (LLM responses, the IDE
//!   proxy, a ClickHouse query), where an overall cap would cut a legitimate
//!   response but a peer that stops sending must still free the connection.
//!   Until 2026-12-15 it carried no timeout at all, and 11 of its 36 callers
//!   set none, so a provider that stopped answering held the connection and
//!   the task awaiting it until the OS gave up
//!   (`internal-docs/2026-12-13-reference-architecture-review.md`, gap G4).
//!
//! What the defaults deliberately leave alone:
//!
//! - **No `https_only`.** The IDE proxy and the local Airhouse and ClickHouse
//!   health probes (`oxy start`) are plain `http://` on loopback, and a
//!   customer's ClickHouse URL may be too. SSRF defence is per site
//!   ([`public_only`], web push's `check_endpoint`), not a client default.
//! - **Redirects stay at reqwest's default (follow up to 10).** A site whose
//!   target URL is caller-supplied disables them itself, next to the reason.
//! - **Proxy and root certificates** come from the environment, as before.
//!
//! This is its own kernel (T0) crate, not a module of `oxy-shared`: its callers
//! span every tier, and keeping it out of the shared kernel keeps `reqwest` out
//! of everything that only needs `OxyError`. `reqwest` and `tokio` are its named
//! kernel exception in `scripts/ci/crate-layers.toml`.
//!
//! A request sent with [`SendGuarded::send_guarded`] goes through its host's
//! circuit breaker ([`breaker`]): after repeated calls with no answer, calls to
//! that host are refused at once for a while instead of each waiting out its
//! deadline.
//!
//! The guard test in `lib_tests.rs` fails the build on a `reqwest::Client`
//! constructed anywhere else outside test code, unless the site is listed in
//! its `ALLOWED` backlog with a reason. The map of every duplicated
//! infrastructure client (HTTP, ClickHouse, Postgres, S3, LLM) and the order
//! to converge them: `internal-docs/infrastructure-clients.md`.

pub mod breaker;
pub mod public_only;

pub use breaker::{SendError, SendGuarded};

use std::sync::OnceLock;
use std::time::Duration;

/// Time allowed to open a TCP connection and finish the TLS handshake.
/// The tightest site before this module used 3s (the IDE proxy, loopback);
/// most used none, which means the OS default of ~2 minutes.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Overall deadline for one request on [`client`], connect to last body byte.
/// Generous for an API exchange; a site that had its own shorter deadline
/// keeps it per request (`RequestBuilder::timeout` overrides this one).
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// The [`Deadline::BetweenReads`] for a query engine that sends nothing until
/// its result is ready (ClickHouse, Looker, Cube, Domo). Ten minutes: longer
/// than any query a person waits on, so it never cuts a slow one that is still
/// running, and short enough that a peer that stopped answering frees the
/// connection and the run awaiting it. The engine's own limit
/// (`max_execution_time`, a Looker query timeout) stays the real ceiling.
pub const QUERY_READ_TIMEOUT: Duration = Duration::from_secs(600);

/// How long an idle pooled connection is kept. reqwest's own default; stated
/// so a change is one line here rather than a surprise.
pub const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(90);

/// `oxy/<workspace version>`. reqwest sends no `User-Agent` by default, and
/// GitHub and Overpass refuse a request without one. A site with its own
/// product string sets it on the builder; a request header always wins over
/// this default.
pub const USER_AGENT: &str = concat!("oxy/", env!("CARGO_PKG_VERSION"));

/// How long a request on a client from [`builder`] may take.
///
/// Required, because a client with none waits on a peer that stopped answering
/// for as long as the socket stays open, holding the connection and whatever
/// awaits it (a request handler, a worker slot). `RequestBuilder::timeout`
/// still overrides it for one request, in either direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deadline {
    /// Connect to last body byte (`ClientBuilder::timeout`). For an exchange
    /// with an API: a token, a lookup, a webhook, a push.
    Total(Duration),
    /// No overall cap, but no single read waits longer than this
    /// (`ClientBuilder::read_timeout`, which restarts after every read and
    /// covers the wait for the response head). For a response that streams or
    /// runs as long as the far side takes: an LLM, a query engine, the IDE
    /// proxy. Pick the longest silence a healthy peer can produce, and say why.
    BetweenReads(Duration),
}

/// A `ClientBuilder` carrying the process defaults — user agent, connect
/// timeout, pool idle timeout — and the caller's [`Deadline`]. For the caller
/// that needs a client of its own; see the module docs for when.
pub fn builder(deadline: Deadline) -> reqwest::ClientBuilder {
    let builder = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(CONNECT_TIMEOUT)
        .pool_idle_timeout(POOL_IDLE_TIMEOUT);
    match deadline {
        Deadline::Total(limit) => builder.timeout(limit),
        Deadline::BetweenReads(limit) => builder.read_timeout(limit),
    }
}

/// The shared client: [`builder`] plus [`REQUEST_TIMEOUT`], built once per
/// process. `reqwest::Client` is an `Arc` inside, so the clone is free and
/// every caller shares one pool.
pub fn client() -> reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            builder(Deadline::Total(REQUEST_TIMEOUT))
                .build()
                // Fails only if the TLS backend cannot initialise, which
                // `reqwest::Client::new()` would also panic on.
                .expect("the shared reqwest client is always constructible")
        })
        .clone()
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
