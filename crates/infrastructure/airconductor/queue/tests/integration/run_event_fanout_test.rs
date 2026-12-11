//! The router's run-event fanout wakes the lifecycle's `RemoteWakes` streams.
//!
//! Moved from a unit test in `orchestrator/router/run_events.rs` (domain
//! AC1e-0c): the fanout leaves with the queue, `RemoteWakes` stays with the
//! run side, so the pair is tested from here, where both are named.

use std::sync::Arc;
use std::time::Duration;

use agentic_runtime::lifecycle::remote_wake::{RemoteWakeSubscription, RemoteWakes};
use oxy_airconductor::router::RunEventFanout;

async fn rang(sub: &RemoteWakeSubscription) -> bool {
    tokio::time::timeout(Duration::from_millis(50), sub.notified())
        .await
        .is_ok()
}

#[tokio::test]
async fn a_payload_wakes_exactly_the_run_it_names() {
    let wakes = Arc::new(RemoteWakes::new());
    let a = wakes.subscribe("run-a");
    let b = wakes.subscribe("run-b");
    let fanout = RunEventFanout::new();
    fanout.bind(wakes.clone());
    assert!(fanout.deliver("run-a"));
    assert!(rang(&a).await);
    assert!(!rang(&b).await);
}

#[tokio::test]
async fn an_unknown_run_and_an_empty_payload_are_ignored() {
    let wakes = Arc::new(RemoteWakes::new());
    let a = wakes.subscribe("run-a");
    let fanout = RunEventFanout::new();
    fanout.bind(wakes.clone());
    assert!(!fanout.deliver("run-z"));
    assert!(!fanout.deliver(""));
    assert!(!fanout.deliver("   "));
    assert!(!rang(&a).await);
}

#[tokio::test]
async fn an_unbound_fanout_drops_the_notification() {
    let fanout = RunEventFanout::new();
    assert!(!fanout.deliver("run-a"));
    fanout.catch_up();
}

#[tokio::test]
async fn a_catch_up_wakes_every_parked_stream() {
    let wakes = Arc::new(RemoteWakes::new());
    let a = wakes.subscribe("run-a");
    let b = wakes.subscribe("run-b");
    let fanout = RunEventFanout::new();
    fanout.bind(wakes.clone());
    fanout.catch_up();
    assert!(rang(&a).await);
    assert!(rang(&b).await);
}
