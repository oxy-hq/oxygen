//! One mint per key, and expired entries leave the cache.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use chrono::{DateTime, Utc};
use tokio::sync::Notify;
use uuid::Uuid;

use super::{AirhouseTokenBroker, BrokerError, CacheEntry, CacheKey, sweep_expired};
use crate::admin::{AirhouseAdminClient, EphemeralCredential, UserRole};

/// Longer than any test should take, so a hang fails instead of stalling.
const GUARD: Duration = Duration::from_secs(20);

/// A broker whose Admin API is nowhere: every mint here is a closure.
fn broker() -> Arc<AirhouseTokenBroker> {
    Arc::new(AirhouseTokenBroker::new(
        AirhouseAdminClient::new("http://127.0.0.1:9", "tok"),
        crate::platform::InstalledPlatformDb::shared(),
    ))
}

fn key(n: u128) -> CacheKey {
    (Uuid::from_u128(n), format!("user:{n}"), UserRole::Reader)
}

fn cred(name: &str, expires_at: DateTime<Utc>) -> EphemeralCredential {
    EphemeralCredential {
        username: name.into(),
        password: format!("tk_{name}"),
        tenant: "acme".into(),
        role: "reader".into(),
        expires_at,
        service_account_id: "sa_acme".into(),
        write_schemas: None,
        shared_session: false,
        uncached_reads: false,
        read_only: false,
        quack_token: None,
    }
}

fn in_an_hour() -> DateTime<Utc> {
    Utc::now() + chrono::Duration::hours(1)
}

fn failure() -> BrokerError {
    BrokerError::TenantNotFound(Uuid::nil())
}

/// Let every spawned task run until it blocks (single-threaded runtime).
async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test(flavor = "current_thread")]
async fn concurrent_misses_for_one_key_mint_once() {
    let broker = broker();
    let calls = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());

    let leader = {
        let (broker, calls, started, release) = (
            broker.clone(),
            calls.clone(),
            started.clone(),
            release.clone(),
        );
        tokio::spawn(async move {
            broker
                .cached_or_mint(key(1), || async {
                    calls.fetch_add(1, Ordering::SeqCst);
                    started.notify_one();
                    release.notified().await;
                    Ok(cred("eph_one", in_an_hour()))
                })
                .await
        })
    };
    started.notified().await;

    let followers: Vec<_> = (0..15)
        .map(|_| {
            let (broker, calls) = (broker.clone(), calls.clone());
            tokio::spawn(async move {
                broker
                    .cached_or_mint(key(1), || async {
                        calls.fetch_add(1, Ordering::SeqCst);
                        Ok(cred("eph_extra", in_an_hour()))
                    })
                    .await
            })
        })
        .collect();
    // Every follower has now run to the gate.
    settle().await;
    release.notify_one();

    let mut names = vec![leader.await.unwrap().expect("leader").username];
    for f in followers {
        names.push(f.await.unwrap().expect("follower").username);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1, "exactly one mint");
    assert!(names.iter().all(|n| n == "eph_one"), "{names:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn different_keys_mint_in_parallel() {
    let broker = broker();
    let a_started = Arc::new(Notify::new());
    let b_started = Arc::new(Notify::new());

    // Each mint waits for the other to have started: serialised, they hang.
    let a = {
        let (broker, mine, theirs) = (broker.clone(), a_started.clone(), b_started.clone());
        tokio::spawn(async move {
            broker
                .cached_or_mint(key(1), || async {
                    mine.notify_one();
                    theirs.notified().await;
                    Ok(cred("eph_a", in_an_hour()))
                })
                .await
        })
    };
    let b = {
        let (broker, mine, theirs) = (broker.clone(), b_started.clone(), a_started.clone());
        tokio::spawn(async move {
            broker
                .cached_or_mint(key(2), || async {
                    mine.notify_one();
                    theirs.notified().await;
                    Ok(cred("eph_b", in_an_hour()))
                })
                .await
        })
    };
    let (a, b) = tokio::time::timeout(GUARD, async { (a.await, b.await) })
        .await
        .expect("keys must not wait for each other");
    assert_eq!(a.unwrap().unwrap().username, "eph_a");
    assert_eq!(b.unwrap().unwrap().username, "eph_b");
}

#[tokio::test]
async fn a_failed_mint_is_not_cached_and_the_next_caller_retries() {
    let broker = broker();
    let calls = AtomicUsize::new(0);

    let first = broker
        .cached_or_mint(key(1), || async {
            calls.fetch_add(1, Ordering::SeqCst);
            Err(failure())
        })
        .await;
    assert!(matches!(first, Err(BrokerError::TenantNotFound(_))));
    assert!(broker.cache.read().await.is_empty(), "nothing cached");

    let second = broker
        .cached_or_mint(key(1), || async {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(cred("eph_ok", in_an_hour()))
        })
        .await
        .expect("retry mints");
    assert_eq!(second.username, "eph_ok");

    // And now it is cached: a third caller does not mint.
    let third = broker
        .cached_or_mint(key(1), || async {
            calls.fetch_add(1, Ordering::SeqCst);
            Err(failure())
        })
        .await
        .expect("cache hit");
    assert_eq!(third.username, "eph_ok");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test(flavor = "current_thread")]
async fn a_cancelled_leader_does_not_strand_the_waiters() {
    let broker = broker();
    let started = Arc::new(Notify::new());

    let leader = {
        let (broker, started) = (broker.clone(), started.clone());
        tokio::spawn(async move {
            broker
                .cached_or_mint(key(1), || async {
                    started.notify_one();
                    std::future::pending::<()>().await;
                    Ok(cred("never", in_an_hour()))
                })
                .await
        })
    };
    started.notified().await;

    let waiter = {
        let broker = broker.clone();
        tokio::spawn(async move {
            broker
                .cached_or_mint(key(1), || async { Ok(cred("eph_next", in_an_hour())) })
                .await
        })
    };
    settle().await;
    leader.abort();
    let _ = leader.await;

    let got = tokio::time::timeout(GUARD, waiter)
        .await
        .expect("the waiter must not hang")
        .unwrap()
        .expect("the waiter mints for itself");
    assert_eq!(got.username, "eph_next");
}

#[test]
fn the_sweep_drops_expired_entries_and_keeps_live_ones() {
    let now = Utc::now();
    let mut cache = std::collections::HashMap::new();
    let entry = |name: &str, at: DateTime<Utc>| CacheEntry {
        cred: cred(name, at),
    };
    cache.insert(key(1), entry("past", now - chrono::Duration::seconds(1)));
    cache.insert(key(2), entry("exactly_now", now));
    // Inside the refresh buffer but not expired: kept, the next mint replaces it.
    cache.insert(key(3), entry("soon", now + chrono::Duration::seconds(10)));
    cache.insert(key(4), entry("live", now + chrono::Duration::hours(1)));

    assert_eq!(sweep_expired(&mut cache, now), 2);
    let mut left: Vec<_> = cache.values().map(|e| e.cred.username.as_str()).collect();
    left.sort();
    assert_eq!(left, ["live", "soon"]);
}

#[tokio::test]
async fn a_mint_removes_the_entries_that_have_expired() {
    let broker = broker();
    {
        let mut cache = broker.cache.write().await;
        cache.insert(
            key(1),
            CacheEntry {
                cred: cred("stale", Utc::now() - chrono::Duration::minutes(5)),
            },
        );
        cache.insert(
            key(2),
            CacheEntry {
                cred: cred("live", in_an_hour()),
            },
        );
    }

    broker
        .cached_or_mint(key(3), || async { Ok(cred("fresh", in_an_hour())) })
        .await
        .expect("mint");

    let cache = broker.cache.read().await;
    assert!(!cache.contains_key(&key(1)), "expired entry swept");
    assert!(cache.contains_key(&key(2)), "live entry survives");
    assert!(cache.contains_key(&key(3)));
}
