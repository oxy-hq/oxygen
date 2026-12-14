//! A per-client rate limit on the public token routes (API-tokens design §8
//! Phase 5): `POST /api/auth/tokens/revoke-leaked`,
//! `POST /api/auth/oidc/exchange`, and the device-code pair
//! `POST /api/auth/cli/device` and `/device/poll`. None has a credential in
//! front of it, so each carries its own budget per client address.
//!
//! The same token bucket the magic-link request uses (`governor`), in process:
//! a coarse brake per replica, not a shared quota — a Postgres write per
//! request to slow down a caller would cost more than what it guards. Each
//! route keeps its own buckets, so a burst of leak reports never starves a
//! CI job's exchange.
//!
//! **The client** is the address our load balancer saw connect: the *last*
//! `X-Forwarded-For` hop, read by `oxy_surface_core::forwarded::client_ip`, the
//! same function audit rows and token usage record. The first hop is whatever
//! the caller wrote, so keying on it would let a caller pick a fresh bucket
//! per request. With no header (a direct connection, a test) every request
//! shares one bucket.
//!
//! **The bucket map is swept as it is used** (`SweptLimiter`). `governor`
//! keeps a bucket per key for the limiter's life, and the key is the caller's
//! to vary: an address here, an email on the magic-link request
//! (`sign_in::ops`, which shares the type). Left alone the map held every key
//! the process had ever seen. Every `SWEEP_EVERY`th check now drops the
//! buckets that have refilled, which answer exactly as a missing one would, so
//! a sweep never forgives a caller still over budget. What stays is the keys
//! charged within one quota period plus one refill interval, and at most
//! `SWEEP_EVERY` checks' worth since the last sweep: a bound set by the request
//! rate over that window, not by uptime. It runs in the request that trips it,
//! with no background task.

use std::hash::Hash;
use std::num::NonZeroU32;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::http::HeaderMap;
use governor::clock::{Clock, DefaultClock};
use governor::middleware::NoOpMiddleware;
use governor::state::keyed::DashMapStateStore;
use governor::{Quota, RateLimiter};
use oxy_surface_core::forwarded::client_ip;

/// Requests per minute one client may make to one route, as a burst that
/// refills at one a second.
pub const PER_MINUTE: u32 = 60;

/// The public routes that are limited, each with its own buckets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PublicRoute {
    RevokeLeaked,
    OidcExchange,
    /// Starting a device-code request writes a row: the brake on filling the
    /// table from one address.
    DeviceStart,
    /// Polling one. Each request is also held to its own interval in the row
    /// (`oxy_authn::token::device_login::poll`); this caps an address polling
    /// many.
    DevicePoll,
}

/// How many checks pass between two sweeps of a limiter's bucket map. A sweep
/// walks every bucket, so this is what spreads that walk thin (a thousandth of
/// the map per check); a lower number keeps the map tighter for more walking.
const SWEEP_EVERY: u64 = 1024;

/// A keyed token bucket that forgets a key once its bucket has refilled (module
/// docs). The clock is a parameter so a test can pass a quota period without
/// waiting for one; production takes the default.
pub(crate) struct SweptLimiter<K, C = DefaultClock>
where
    K: Hash + Eq + Clone,
    C: Clock,
{
    buckets: RateLimiter<K, DashMapStateStore<K>, C, NoOpMiddleware<C::Instant>>,
    /// Checks made so far, which is all that paces the sweep.
    checks: AtomicU64,
}

impl<K: Hash + Eq + Clone> SweptLimiter<K> {
    pub(crate) fn new(quota: Quota) -> Self {
        Self::with_clock(quota, DefaultClock::default())
    }
}

impl<K, C> SweptLimiter<K, C>
where
    K: Hash + Eq + Clone,
    C: Clock,
{
    pub(crate) fn with_clock(quota: Quota, clock: C) -> Self {
        Self {
            buckets: RateLimiter::dashmap_with_clock(quota, clock),
            checks: AtomicU64::new(0),
        }
    }

    /// Charge one request to `key`: `None` when it may go ahead; otherwise the
    /// whole seconds to wait (at least one).
    pub(crate) fn check(&self, key: &K) -> Option<u64> {
        let verdict = match self.buckets.check_key(key) {
            Ok(()) => None,
            Err(not_until) => {
                let wait = not_until.wait_time_from(self.buckets.clock().now());
                Some(wait.as_secs().max(1))
            }
        };
        if self.checks.fetch_add(1, Ordering::Relaxed) % SWEEP_EVERY == SWEEP_EVERY - 1 {
            self.sweep();
        }
        verdict
    }

    /// Drop every bucket that has been full for a refill interval, and give
    /// the freed table back: without the shrink a burst of keys would leave its
    /// high-water allocation behind after the keys were gone.
    pub(crate) fn sweep(&self) {
        self.buckets.retain_recent();
        self.buckets.shrink_to_fit();
    }

    /// Buckets held right now.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.buckets.len()
    }
}

/// One limiter: a bucket per `(route, client)`.
pub struct Limiter(SweptLimiter<(PublicRoute, String)>);

fn quota_per_minute(n: u32) -> Quota {
    Quota::per_minute(NonZeroU32::new(n).unwrap_or(NonZeroU32::MIN))
}

impl Limiter {
    pub fn per_minute(n: u32) -> Self {
        Self(SweptLimiter::new(quota_per_minute(n)))
    }

    /// `None` when the request may go ahead; otherwise the whole seconds to
    /// wait (at least one).
    pub fn check(&self, route: PublicRoute, client: &str) -> Option<u64> {
        self.0.check(&(route, client.to_string()))
    }
}

static LIMITER: LazyLock<Limiter> = LazyLock::new(|| Limiter::per_minute(PER_MINUTE));

/// The client a request is limited as. See the module docs.
pub fn client_key(headers: &HeaderMap) -> String {
    client_ip(headers).unwrap_or_else(|| "direct".to_string())
}

/// Charge one request to `route` for this request's client: `Some(seconds)`
/// when it is over budget.
pub fn check(route: PublicRoute, headers: &HeaderMap) -> Option<u64> {
    LIMITER.check(route, &client_key(headers))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use governor::clock::FakeRelativeClock;

    use super::*;

    type FakeLimiter = SweptLimiter<(PublicRoute, String), FakeRelativeClock>;

    /// The shipped quota and key shape, on a clock the test moves.
    fn on_fake_clock(per_minute: u32) -> (FakeLimiter, FakeRelativeClock) {
        let clock = FakeRelativeClock::default();
        let limiter = SweptLimiter::with_clock(quota_per_minute(per_minute), clock.clone());
        (limiter, clock)
    }

    fn client(i: u32) -> (PublicRoute, String) {
        (
            PublicRoute::DeviceStart,
            format!("10.0.{}.{}", i / 250, i % 250),
        )
    }

    /// The bound: a client's bucket is gone once its minute (and one refill
    /// interval) has passed, and not a moment before for one still drawing down.
    #[test]
    fn a_sweep_drops_the_clients_whose_minute_has_passed() {
        let (limiter, clock) = on_fake_clock(PER_MINUTE);
        for i in 0..500 {
            assert_eq!(limiter.check(&client(i)), None);
        }
        let spent = (PublicRoute::OidcExchange, "spent".to_string());
        for _ in 1..=PER_MINUTE {
            assert_eq!(limiter.check(&spent), None);
        }
        assert_eq!(limiter.len(), 501);

        limiter.sweep();
        assert_eq!(limiter.len(), 501, "nothing has refilled yet");

        // Half a minute: one request refilled long ago, sixty have not.
        clock.advance(Duration::from_secs(30));
        limiter.sweep();
        assert_eq!(limiter.len(), 1, "only the client still drawing down stays");

        // The period plus one refill interval (a second, at sixty a minute).
        clock.advance(Duration::from_secs(31));
        limiter.sweep();
        assert_eq!(limiter.len(), 0, "a full bucket is not worth an entry");
    }

    /// Nothing calls the sweep but `check` itself: the `SWEEP_EVERY`th one.
    #[test]
    fn the_sweep_runs_on_its_own_every_so_many_checks() {
        let (limiter, clock) = on_fake_clock(PER_MINUTE);
        for i in 0..100 {
            limiter.check(&client(i));
        }
        clock.advance(Duration::from_secs(120));
        let live = (PublicRoute::DevicePoll, "live".to_string());
        for _ in 100..SWEEP_EVERY - 1 {
            limiter.check(&live);
        }
        assert_eq!(limiter.len(), 101, "one check short of the sweep");
        limiter.check(&live);
        assert_eq!(limiter.len(), 1, "the hundred idle clients were swept");
    }

    /// A sweep only drops what answers as a missing bucket would, so it can
    /// never be a way to get a budget back early.
    #[test]
    fn a_sweep_never_forgives_a_client_still_over_budget() {
        let (limiter, clock) = on_fake_clock(3);
        let key = client(1);
        for _ in 0..3 {
            assert_eq!(limiter.check(&key), None);
        }
        assert!(limiter.check(&key).is_some());
        clock.advance(Duration::from_secs(5));
        limiter.sweep();
        assert_eq!(limiter.len(), 1);
        assert!(
            limiter.check(&key).is_some(),
            "still over budget after the sweep"
        );
    }

    #[test]
    fn a_client_past_its_budget_is_told_to_wait() {
        let limiter = Limiter::per_minute(3);
        for _ in 0..3 {
            assert_eq!(limiter.check(PublicRoute::RevokeLeaked, "1.2.3.4"), None);
        }
        let wait = limiter.check(PublicRoute::RevokeLeaked, "1.2.3.4");
        assert!(wait.is_some_and(|s| s >= 1), "{wait:?}");
    }

    #[test]
    fn each_client_and_each_route_has_its_own_bucket() {
        let limiter = Limiter::per_minute(1);
        assert_eq!(limiter.check(PublicRoute::RevokeLeaked, "a"), None);
        assert!(limiter.check(PublicRoute::RevokeLeaked, "a").is_some());
        assert_eq!(limiter.check(PublicRoute::RevokeLeaked, "b"), None);
        assert_eq!(limiter.check(PublicRoute::OidcExchange, "a"), None);
    }

    #[test]
    fn the_client_is_the_hop_the_load_balancer_appended() {
        let mut headers = HeaderMap::new();
        assert_eq!(client_key(&headers), "direct");
        headers.insert("x-forwarded-for", "6.6.6.6, 10.0.0.1".parse().unwrap());
        assert_eq!(
            client_key(&headers),
            "10.0.0.1",
            "the caller wrote the first"
        );
        headers.insert("x-forwarded-for", "203.0.113.9".parse().unwrap());
        assert_eq!(client_key(&headers), "203.0.113.9");
        // Sent on two lines, it is still the last entry of the last line.
        headers.insert("x-forwarded-for", "6.6.6.6".parse().unwrap());
        headers.append("x-forwarded-for", "7.7.7.7, 10.0.0.1".parse().unwrap());
        assert_eq!(client_key(&headers), "10.0.0.1");
    }

    #[test]
    fn the_shipped_budget_is_sixty_a_minute() {
        assert_eq!(PER_MINUTE, 60);
        let limiter = Limiter::per_minute(PER_MINUTE);
        for _ in 0..PER_MINUTE {
            assert_eq!(limiter.check(PublicRoute::OidcExchange, "c"), None);
        }
        assert!(limiter.check(PublicRoute::OidcExchange, "c").is_some());
    }
}
