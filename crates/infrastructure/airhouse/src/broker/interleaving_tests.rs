//! The credential cache's single flight, over any interleaving.
//!
//! `single_flight_tests` pins the shapes one at a time (one mint for many
//! callers, parallel keys, a cancelled leader). This asks the same of arbitrary
//! mixes: callers of a few keys, each of which mints successfully, fails, or
//! never finishes and is cancelled, all started together. Whatever the mix:
//!
//! - one key never has two mints running at once;
//! - one key never mints successfully twice (a hit serves the rest);
//! - a failure is never in the cache: a key holds a credential if and only if
//!   one of its mints succeeded, and it is that credential;
//! - when every caller is done or cancelled, no gate is left in the map.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::{DateTime, Utc};
use proptest::prelude::*;
use tokio::task::JoinHandle;
use uuid::Uuid;

use super::{AirhouseTokenBroker, BrokerError, CacheKey};
use crate::admin::{AirhouseAdminClient, EphemeralCredential, UserRole};

const KEYS: u128 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mint {
    Succeeds,
    Fails,
    /// Never finishes, and is cancelled.
    Hangs,
}

/// A running mint counts itself in and, however its future ends (finished,
/// failed or dropped by a cancel), out.
struct Running<'a> {
    now: &'a AtomicUsize,
}

impl<'a> Running<'a> {
    fn enter(now: &'a AtomicUsize, max: &AtomicUsize) -> Self {
        let n = now.fetch_add(1, Ordering::SeqCst) + 1;
        max.fetch_max(n, Ordering::SeqCst);
        Self { now }
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.now.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Default)]
struct Book {
    /// Mints running now, and the most there were at once, per key.
    now: [AtomicUsize; KEYS as usize],
    most: [AtomicUsize; KEYS as usize],
    /// Successful mints per key.
    succeeded: [AtomicUsize; KEYS as usize],
}

fn key(n: u128) -> CacheKey {
    (Uuid::from_u128(n), format!("user:{n}"), UserRole::Reader)
}

fn cred(name: String, expires_at: DateTime<Utc>) -> EphemeralCredential {
    EphemeralCredential {
        username: name,
        password: "tk".into(),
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

async fn settle() {
    for _ in 0..40 {
        tokio::task::yield_now().await;
    }
}

/// Run `callers` (key, behaviour) together; return the book, the broker, and
/// each caller's answer (`None` for one that was cancelled).
async fn run(
    callers: &[(u8, Mint)],
) -> (
    Arc<Book>,
    Arc<AirhouseTokenBroker>,
    Vec<Option<Result<String, ()>>>,
) {
    let broker = Arc::new(AirhouseTokenBroker::new(
        AirhouseAdminClient::new("http://127.0.0.1:9", "tok"),
        crate::platform::InstalledPlatformDb::shared(),
    ));
    let book = Arc::new(Book::default());
    let expires = Utc::now() + chrono::Duration::hours(1);

    let handles: Vec<(Mint, JoinHandle<Result<String, ()>>)> = callers
        .iter()
        .enumerate()
        .map(|(i, &(k, mint))| {
            let (broker, book) = (broker.clone(), book.clone());
            let handle = tokio::spawn(async move {
                let slot = k as usize;
                broker
                    .cached_or_mint(key(k as u128), || async move {
                        let _running = Running::enter(&book.now[slot], &book.most[slot]);
                        tokio::task::yield_now().await;
                        match mint {
                            Mint::Succeeds => {
                                book.succeeded[slot].fetch_add(1, Ordering::SeqCst);
                                Ok(cred(format!("ok-{k}-{i}"), expires))
                            }
                            Mint::Fails => Err(BrokerError::TenantNotFound(Uuid::nil())),
                            Mint::Hangs => std::future::pending().await,
                        }
                    })
                    .await
                    .map(|c| c.username)
                    .map_err(|_| ())
            });
            (mint, handle)
        })
        .collect();

    // A hanging mint is cancelled; the caller behind it takes the gate and
    // behaves as its own mint says, so cancel again until only callers that can
    // finish are left.
    let mut answers: Vec<Option<Result<String, ()>>> = vec![None; handles.len()];
    let mut pending: Vec<(usize, Mint, JoinHandle<Result<String, ()>>)> = handles
        .into_iter()
        .enumerate()
        .map(|(i, (m, h))| (i, m, h))
        .collect();
    while !pending.is_empty() {
        settle().await;
        let mut waiting = Vec::new();
        for (i, mint, handle) in pending {
            if handle.is_finished() {
                answers[i] = handle.await.ok();
            } else if mint == Mint::Hangs {
                handle.abort();
                let _ = handle.await;
            } else {
                waiting.push((i, mint, handle));
            }
        }
        pending = waiting;
    }
    (book, broker, answers)
}

fn behaviour() -> impl Strategy<Value = Mint> {
    prop_oneof![
        3 => Just(Mint::Succeeds),
        3 => Just(Mint::Fails),
        2 => Just(Mint::Hangs),
    ]
}

fn callers() -> impl Strategy<Value = Vec<(u8, Mint)>> {
    proptest::collection::vec((0..KEYS as u8, behaviour()), 1..14)
}

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime")
        .block_on(f)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn one_key_never_has_two_mints_at_once(callers in callers()) {
        let (book, _, _) = block_on(run(&callers));
        for slot in 0..KEYS as usize {
            prop_assert!(book.most[slot].load(Ordering::SeqCst) <= 1, "key {slot}");
            prop_assert_eq!(book.now[slot].load(Ordering::SeqCst), 0, "a mint outlived its caller");
        }
    }

    #[test]
    fn one_key_never_mints_successfully_twice(callers in callers()) {
        let (book, _, _) = block_on(run(&callers));
        for slot in 0..KEYS as usize {
            prop_assert!(book.succeeded[slot].load(Ordering::SeqCst) <= 1, "key {slot}");
        }
    }

    #[test]
    fn a_failure_is_never_cached_and_a_success_always_is(callers in callers()) {
        let (book, broker, _) = block_on(run(&callers));
        let cache: HashMap<u128, String> = block_on(async {
            broker
                .cache
                .read()
                .await
                .iter()
                .map(|(k, v)| (k.0.as_u128(), v.cred.username.clone()))
                .collect()
        });
        for slot in 0..KEYS as usize {
            let stored = cache.get(&(slot as u128));
            let ok = book.succeeded[slot].load(Ordering::SeqCst);
            prop_assert_eq!(stored.is_some(), ok == 1, "key {}: {:?}", slot, stored);
            if let Some(name) = stored {
                prop_assert!(name.starts_with(&format!("ok-{slot}-")), "{name}");
            }
        }
        prop_assert_eq!(cache.len(), cache.keys().count());
    }

    #[test]
    fn no_gate_is_left_when_every_caller_is_done_or_cancelled(callers in callers()) {
        let (_, broker, _) = block_on(run(&callers));
        prop_assert_eq!(broker.flights.open_gates(), 0);
    }

    /// Every caller that ran to the end of a key that had a success got that
    /// success's credential: the others read it, none minted their own.
    #[test]
    fn callers_after_a_success_all_read_the_same_credential(callers in callers()) {
        let (_, _, answers) = block_on(run(&callers));
        for slot in 0..KEYS as u8 {
            let names: Vec<&String> = callers
                .iter()
                .zip(&answers)
                .filter(|((k, _), _)| *k == slot)
                .filter_map(|(_, a)| a.as_ref()?.as_ref().ok())
                .collect();
            prop_assert!(names.windows(2).all(|w| w[0] == w[1]), "key {slot}: {names:?}");
        }
    }
}
