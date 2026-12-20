//! The gate: same key waits, different keys do not, a cancelled holder lets
//! the next in, and no gate outlives its users.

use std::future::Future;
use std::pin::pin;
use std::task::Poll;

use super::{Flight, Flights};

/// Longer than any test should take, so a lost wake-up fails instead of hanging.
const GUARD: std::time::Duration = std::time::Duration::from_secs(20);

/// Await a gate that must open, or fail.
async fn opens<K: std::hash::Hash + Eq>(fut: impl Future<Output = Flight<K>>) -> Flight<K> {
    tokio::time::timeout(GUARD, fut)
        .await
        .expect("the gate never opened")
}

/// Poll `fut` once: `Some(output)` if it was ready, `None` if it is waiting.
async fn poll_once<F: Future>(fut: std::pin::Pin<&mut F>) -> Option<F::Output> {
    let mut fut = fut;
    std::future::poll_fn(|cx| match fut.as_mut().poll(cx) {
        Poll::Ready(out) => Poll::Ready(Some(out)),
        Poll::Pending => Poll::Ready(None),
    })
    .await
}

#[tokio::test]
async fn a_second_entry_for_the_same_key_waits_for_the_first_to_drop() {
    let flights = Flights::<&str>::new();
    let first = flights.enter(&"k").await;

    let mut second = pin!(flights.enter(&"k"));
    assert!(poll_once(second.as_mut()).await.is_none(), "must wait");

    drop(first);
    drop(opens(second).await);
}

#[tokio::test]
async fn different_keys_do_not_wait_for_each_other() {
    let flights = Flights::<&str>::new();
    let _a = flights.enter(&"a").await;
    let mut b = pin!(flights.enter(&"b"));
    assert!(
        poll_once(b.as_mut()).await.is_some(),
        "key b must not wait for key a"
    );
}

#[tokio::test]
async fn a_cancelled_holder_lets_the_next_caller_in() {
    let flights = std::sync::Arc::new(Flights::<&'static str>::new());
    let held = std::sync::Arc::new(tokio::sync::Notify::new());

    let leader = {
        let (flights, held) = (flights.clone(), held.clone());
        tokio::spawn(async move {
            let _flight = flights.enter(&"k").await;
            held.notify_one();
            std::future::pending::<()>().await;
        })
    };
    held.notified().await;

    let mut next = pin!(flights.enter(&"k"));
    assert!(poll_once(next.as_mut()).await.is_none(), "leader holds it");

    leader.abort();
    let _ = leader.await;
    drop(opens(next).await);
}

#[tokio::test]
async fn a_gate_leaves_the_map_when_nobody_holds_or_waits() {
    let flights = Flights::<&str>::new();
    assert_eq!(flights.open_gates(), 0);

    let first = flights.enter(&"k").await;
    let mut second = pin!(flights.enter(&"k"));
    assert!(poll_once(second.as_mut()).await.is_none());
    assert_eq!(flights.open_gates(), 1);

    // A waiter still needs the gate, so the holder leaving does not drop it.
    drop(first);
    assert_eq!(flights.open_gates(), 1);

    drop(opens(second).await);
    assert_eq!(flights.open_gates(), 0, "the map must not grow");
}
