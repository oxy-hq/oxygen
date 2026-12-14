//! A brake on failed deliveries, applied before a webhook request reads
//! anything.
//!
//! ## Why a webhook reads Postgres before it verifies
//!
//! The signing key is an app secret, so the route cannot check a signature
//! until it has found the app, its served build, the function's `webhook`
//! block and the secret: about six indexed reads. A forged request costs those
//! reads every time, and the route is anonymous. Admission control bounds how
//! many run at once per replica; nothing bounded how many one sender could
//! make.
//!
//! ## What is limited: failures, per address and endpoint
//!
//! A request that ended in a `4xx` (no such webhook, no secret, a missing or
//! wrong signature) is a strike against the pair *(client address, endpoint)*.
//! Past [`FAILURES_PER_WINDOW`] strikes in one [`WINDOW`], that address is
//! answered `429` with `Retry-After` for the rest of the window, before the
//! database is touched. A delivery that verifies is never charged, so a
//! provider whose secret is right is never refused here, however many events
//! it sends.
//!
//! **Why not per address alone.** Providers send every customer's webhooks
//! from the same few egress addresses. A brake on the address would let one
//! app with a stale secret, or one deleted app whose provider still retries,
//! cut that provider off from every other org on the platform. Keyed on the
//! endpoint too, it only quiets an endpoint that is already failing that
//! sender. A sender spreading forgeries over many endpoints is the edge's to
//! limit (the WAF rate rule); a path that names nothing costs one or two reads.
//!
//! **The client** is the address the load balancer saw connect, the last
//! `X-Forwarded-For` hop (`oxy_shared::forwarded::client_ip`), as for the
//! public token routes. **With no header the brake does not apply**: every
//! sender would share one key per endpoint, and anyone could spend that key's
//! strikes with unsigned posts and get the real provider's signed deliveries
//! refused. A deployment with no forwarding proxy in front gets no brake, and
//! loses nothing it had before.
//!
//! **In process, per replica, and bounded**, like the other public limiters: a
//! coarse brake, not a quota. A shared count would cost a write per request,
//! which is what this saves. The key is the client address and a 64-bit hash
//! of the endpoint, never the path text, so a sender choosing long or fresh
//! paths stores a few dozen bytes a key. The map is swept as it is used and
//! bounded twice, and a pair that does not fit goes uncounted (its delivery
//! still runs and is still verified) rather than growing the map:
//!
//! - **One address holds at most [`MAX_ENDPOINTS_PER_CLIENT`] endpoints.** A
//!   sender spraying fresh paths fills only its own share, so filling the
//!   whole map takes thousands of addresses, not one.
//! - **The map holds at most [`MAX_TALLIES`] pairs.** When it is full and a
//!   sweep frees nothing, it notes when its oldest window ends, and until then
//!   a new pair is turned away without another scan. A full map never costs
//!   more than a lookup, so the requests the brake exists to make cheap stay
//!   cheap.
//!
//! **After a fix.** An operator who corrects a secret may find the provider's
//! address still refused for up to one window. Providers retry a `429`, so the
//! delivery lands on a later attempt.

use std::collections::HashMap;
use std::future::Future;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, HeaderValue, StatusCode, header::RETRY_AFTER};
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;

/// Failed deliveries one address may make to one endpoint in a [`WINDOW`]
/// before the rest of the window is refused unread. Well above what a
/// provider retrying one failing event sends, and far below a flood.
pub const FAILURES_PER_WINDOW: u32 = 30;

/// The window strikes are counted over.
pub const WINDOW: Duration = Duration::from_secs(60);

/// Checks between two sweeps of the map.
const SWEEP_EVERY: u64 = 1024;

/// The most pairs counted at once. A tally is a short address, a hash and a
/// count, so this is a few MiB however the paths are chosen.
pub const MAX_TALLIES: usize = 100_000;

/// The most endpoints one address is counted against at once. Far above the
/// failing endpoints one provider address has in a minute; a sender over it is
/// spraying paths, which the edge limits.
pub const MAX_ENDPOINTS_PER_CLIENT: usize = 64;

/// What a request is counted under: its client, and a hash of the endpoint
/// its path names ([`key`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Key {
    client: String,
    endpoint: u64,
}

impl Key {
    #[cfg(test)]
    pub(super) fn new(client: &str, endpoint: u64) -> Self {
        Self {
            client: client.to_owned(),
            endpoint,
        }
    }
}

/// Strikes counted for one pair, in a fixed window from its first strike.
#[derive(Clone, Copy, Debug)]
struct Tally {
    since: Instant,
    failures: u32,
}

impl Tally {
    fn is_current(&self, now: Instant, window: Duration) -> bool {
        now.saturating_duration_since(self.since) < window
    }
}

/// The tallies, by client and then endpoint, with their total.
#[derive(Default)]
struct Map {
    clients: HashMap<String, HashMap<u64, Tally>>,
    len: usize,
    /// Set when the map was full and a sweep freed nothing: no room can open
    /// before this, so a new pair is turned away without another sweep.
    full_until: Option<Instant>,
    /// Full sweeps run, so a test can see a full map is not rescanned.
    #[cfg(test)]
    sweeps: u64,
}

impl Map {
    fn get(&self, key: &Key) -> Option<&Tally> {
        self.clients.get(&key.client)?.get(&key.endpoint)
    }

    /// Drop the tallies whose window has ended, and the clients left with
    /// none. Returns when the oldest remaining window ends.
    fn sweep(&mut self, now: Instant, window: Duration) -> Option<Instant> {
        #[cfg(test)]
        {
            self.sweeps += 1;
        }
        let mut len = 0;
        let mut oldest: Option<Instant> = None;
        self.clients.retain(|_, endpoints| {
            endpoints.retain(|_, t| t.is_current(now, window));
            for t in endpoints.values() {
                oldest = Some(oldest.map_or(t.since, |o| o.min(t.since)));
            }
            len += endpoints.len();
            !endpoints.is_empty()
        });
        self.len = len;
        self.full_until = None;
        oldest.map(|since| since + window)
    }

    /// Whether a pair not yet counted may be added, sweeping when the map is
    /// full unless a sweep has already said no room opens before `now`.
    fn has_room(&mut self, key: &Key, now: Instant, window: Duration, capacity: usize) -> bool {
        if let Some(endpoints) = self.clients.get_mut(&key.client)
            && endpoints.len() >= MAX_ENDPOINTS_PER_CLIENT
        {
            let before = endpoints.len();
            endpoints.retain(|_, t| t.is_current(now, window));
            self.len -= before - endpoints.len();
            if endpoints.len() >= MAX_ENDPOINTS_PER_CLIENT {
                return false;
            }
        }
        if self.len < capacity {
            return true;
        }
        if self.full_until.is_some_and(|until| now < until) {
            return false;
        }
        let oldest_ends = self.sweep(now, window);
        if self.len < capacity {
            return true;
        }
        self.full_until = oldest_ends;
        false
    }
}

/// Failed deliveries per *(client, endpoint)* key. Time is passed in, so a
/// test can cross a window without waiting for one.
pub(super) struct Strikes {
    tallies: Mutex<Map>,
    limit: u32,
    window: Duration,
    capacity: usize,
    checks: AtomicU64,
}

impl Strikes {
    pub(super) fn new(limit: u32, window: Duration) -> Self {
        Self::with_capacity(limit, window, MAX_TALLIES)
    }

    pub(super) fn with_capacity(limit: u32, window: Duration, capacity: usize) -> Self {
        Self {
            tallies: Mutex::new(Map::default()),
            limit: limit.max(1),
            window,
            capacity: capacity.max(1),
            checks: AtomicU64::new(0),
        }
    }

    /// `Some(seconds)` when `key` is over its budget for the current window:
    /// the whole seconds until the window ends, at least one.
    pub(super) fn refused(&self, key: &Key, now: Instant) -> Option<u64> {
        let verdict = {
            let tallies = self.tallies.lock();
            tallies
                .get(key)
                .filter(|t| t.is_current(now, self.window) && t.failures >= self.limit)
                .map(|t| {
                    let ends = t.since + self.window;
                    ends.saturating_duration_since(now).as_secs().max(1)
                })
        };
        if self.checks.fetch_add(1, Ordering::Relaxed) % SWEEP_EVERY == SWEEP_EVERY - 1 {
            self.sweep(now);
        }
        verdict
    }

    /// Count one failed delivery against `key`. Returns `true` on the strike
    /// that reaches the limit, so the caller logs a pair once per window.
    ///
    /// A key not yet counted is not added when its client already holds
    /// [`MAX_ENDPOINTS_PER_CLIENT`] current endpoints, or the map is at
    /// [`MAX_TALLIES`] and no room can open yet: it goes uncounted.
    pub(super) fn strike(&self, key: &Key, now: Instant) -> bool {
        let mut map = self.tallies.lock();
        if map.get(key).is_none() && !map.has_room(key, now, self.window, self.capacity) {
            return false;
        }
        let map = &mut *map;
        let endpoints = map.clients.entry(key.client.clone()).or_default();
        let tally = endpoints.entry(key.endpoint).or_insert_with(|| {
            map.len += 1;
            Tally {
                since: now,
                failures: 0,
            }
        });
        if !tally.is_current(now, self.window) {
            *tally = Tally {
                since: now,
                failures: 0,
            };
        }
        tally.failures = tally.failures.saturating_add(1);
        tally.failures == self.limit
    }

    /// Drop every tally whose window has ended: it answers as a missing one
    /// would, so a sweep never forgives a pair still over budget.
    pub(super) fn sweep(&self, now: Instant) {
        let mut map = self.tallies.lock();
        map.sweep(now, self.window);
        map.clients.shrink_to_fit();
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        let map = self.tallies.lock();
        debug_assert_eq!(
            map.len,
            map.clients.values().map(HashMap::len).sum::<usize>()
        );
        map.len
    }

    #[cfg(test)]
    pub(super) fn sweeps(&self) -> u64 {
        self.tallies.lock().sweeps
    }
}

static STRIKES: LazyLock<Strikes> = LazyLock::new(|| Strikes::new(FAILURES_PER_WINDOW, WINDOW));

/// The key a request is counted under: its client, and a hash of the
/// endpoint its path names. `None` when the request carries no client address,
/// and then the brake does not apply (module docs).
///
/// Each segment is hashed with its length, so two paths that join to the same
/// text are two endpoints. A collision only merges two endpoints of the same
/// client, so a sender who found one could only spend its own strikes.
pub(super) fn key(headers: &HeaderMap, endpoint: &[&str]) -> Option<Key> {
    use std::hash::{Hash, Hasher};
    let client = oxy_shared::forwarded::client_ip(headers)?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for segment in endpoint {
        segment.len().hash(&mut hasher);
        segment.hash(&mut hasher);
    }
    Some(Key {
        client,
        endpoint: hasher.finish(),
    })
}

/// The answer to a pair over its budget.
fn too_many(retry_after_secs: u64) -> Response {
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        "too many failed deliveries to this webhook from this address; retry later",
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(&retry_after_secs.to_string()) {
        response.headers_mut().insert(RETRY_AFTER, value);
    }
    response
}

/// Run `deliver` unless `key` is over its budget, and count a strike when it
/// answers `4xx`. A refused request never polls `deliver`, so it reads
/// nothing. A `5xx` is ours (the database, the queue) and is not the sender's
/// strike; a `2xx` is a verified delivery.
pub(super) async fn guarded<F>(strikes: &Strikes, key: &Key, deliver: F) -> Response
where
    F: Future<Output = Result<StatusCode, (StatusCode, String)>>,
{
    if let Some(wait) = strikes.refused(key, Instant::now()) {
        return too_many(wait);
    }
    let outcome = deliver.await;
    if let Err((status, _)) = &outcome
        && status.is_client_error()
        && strikes.strike(key, Instant::now())
    {
        tracing::warn!(
            failures = strikes.limit,
            window_secs = strikes.window.as_secs(),
            "app webhook: an address reached its failed-delivery limit for this endpoint; \
             refusing it unread for the rest of the window"
        );
    }
    outcome.into_response()
}

/// [`guarded`] over the process's own tallies; with no client address
/// (`key` is `None`) the delivery runs unguarded.
pub(super) async fn guard<F>(key: Option<&Key>, deliver: F) -> Response
where
    F: Future<Output = Result<StatusCode, (StatusCode, String)>>,
{
    match key {
        Some(key) => guarded(&STRIKES, key, deliver).await,
        None => deliver.await.into_response(),
    }
}

#[cfg(test)]
#[path = "strikes_tests.rs"]
mod tests;
