//! The process's cache, through its public calls. Each test keys its own
//! project, so tests sharing the process's cache never see each other's
//! results; the ones that reset or attach a listener are the exception, and
//! assert only on what they stored themselves afterwards.

use std::time::{Duration, Instant};

use bytes::Bytes;
use oxy_shared::read_plane::{
    INVALIDATION_VERSION, Invalidation, Plane as DataPlane, ReadSet, RelationKey, Scope,
    Uncacheable,
};
use uuid::Uuid;

use super::*;
use crate::custom_apps_functions::read_plane::key::body_digest;

fn key() -> FnCacheKey {
    FnCacheKey {
        project_id: Uuid::new_v4(),
        app_id: Uuid::new_v4(),
        env: "production".into(),
        pin_scope: String::new(),
        build_id: Uuid::new_v4(),
        function: "orders".into(),
        viewer: [7; 32],
        body: body_digest(b"{}"),
    }
}

fn orders() -> RelationKey {
    RelationKey::new(DataPlane::Oltp, "production", Some("app_x"), Some("orders"))
}

fn entry(body: &[u8]) -> FnCacheEntry {
    let now = Instant::now();
    FnCacheEntry {
        body: Bytes::copy_from_slice(body),
        http_status: 200,
        etag: "\"etag\"".into(),
        read_set: ReadSet {
            relations: [orders()].into_iter().collect(),
            ..ReadSet::default()
        },
        stored_at: now,
        expires_at: now + Duration::from_secs(60),
    }
}

fn wrote_orders(project: Uuid) -> Invalidation {
    Invalidation {
        v: INVALIDATION_VERSION,
        project_id: project,
        source: "function".into(),
        scope: Scope::Relations(vec![orders()]),
    }
}

async fn lead(k: &FnCacheKey) -> LeadGuard {
    match begin(k).await {
        Flight::Lead(guard) => guard,
        other => panic!("expected to lead, got {other:?}"),
    }
}

#[tokio::test]
async fn a_stored_result_answers_the_next_lookup() {
    let k = key();
    put(lead(&k).await, entry(b"[1]"));
    match begin(&k).await {
        Flight::Hit(hit) => assert_eq!(hit.body.as_ref(), b"[1]"),
        other => panic!("expected a hit, got {other:?}"),
    }
}

#[tokio::test]
async fn a_write_while_the_run_reads_refuses_its_store() {
    let k = key();
    let guard = lead(&k).await;
    apply(&wrote_orders(k.project_id));
    put(guard, entry(b"[stale]"));
    assert!(
        peek(&k).is_none(),
        "a result that raced the write is not kept"
    );
    assert!(matches!(begin(&k).await, Flight::Lead(_)));
}

#[tokio::test]
async fn a_write_drops_what_was_stored_and_counts_it() {
    let k = key();
    put(lead(&k).await, entry(b"[1]"));
    assert_eq!(apply(&wrote_orders(Uuid::new_v4())), 0, "another project");
    assert_eq!(apply(&wrote_orders(k.project_id)), 1);
    assert!(peek(&k).is_none());
}

#[tokio::test]
async fn only_a_small_successful_cacheable_result_is_kept() {
    let mut failed = entry(b"{}");
    failed.http_status = 500;
    let large = entry(&vec![b'x'; MAX_BODY_BYTES]);
    let mut random = entry(b"[4]");
    random.read_set.uncacheable = Some(Uncacheable::Random);
    for refused in [failed, large, random] {
        assert!(!storable(&refused));
        let k = key();
        put(lead(&k).await, refused);
        assert!(peek(&k).is_none());
    }
    assert!(storable(&entry(&vec![b'x'; MAX_BODY_BYTES - 1])));
}

#[tokio::test]
async fn an_observed_result_keeps_its_etag_and_never_answers() {
    let k = key();
    put_etag(super::lead(&k), entry(b"[secret]"));
    let kept = peek(&k).expect("the etag is kept");
    assert_eq!(kept.etag, "\"etag\"");
    assert!(
        kept.body.is_empty(),
        "no result bytes are kept in observe mode"
    );
    assert!(matches!(begin(&k).await, Flight::Lead(_)));
}

#[tokio::test]
async fn a_caller_waits_for_the_leader_of_its_key_and_takes_its_result() {
    let k = key();
    let guard = lead(&k).await;
    let follower = tokio::spawn({
        let k = k.clone();
        async move { begin(&k).await }
    });
    tokio::task::yield_now().await;
    put(guard, entry(b"[led]"));
    match follower.await.expect("the follower finishes") {
        Flight::Hit(hit) => assert_eq!(hit.body.as_ref(), b"[led]"),
        other => panic!("expected the leader's result, got {other:?}"),
    }
}

#[tokio::test]
async fn a_leader_that_stores_nothing_lets_its_followers_run() {
    let k = key();
    let guard = lead(&k).await;
    let follower = tokio::spawn({
        let k = k.clone();
        async move { begin(&k).await }
    });
    tokio::task::yield_now().await;
    drop(guard);
    assert!(matches!(
        follower.await.expect("the follower finishes"),
        Flight::Run
    ));
    assert!(
        matches!(begin(&k).await, Flight::Lead(_)),
        "with the leader gone the next caller leads"
    );
}

#[tokio::test]
async fn a_reset_drops_everything_and_refuses_a_run_begun_before_it() {
    let stored = key();
    put(lead(&stored).await, entry(b"[1]"));
    let running = key();
    let guard = lead(&running).await;
    reset();
    assert!(peek(&stored).is_none());
    put(guard, entry(b"[2]"));
    assert!(peek(&running).is_none());
}

/// A build is known for the fan-out gate's settle time before its runs may
/// be kept. Sleeps that long: the condition is the time itself.
#[test]
fn a_new_build_settles_after_the_fan_out_gate_window() {
    let build = Uuid::new_v4();
    assert!(!build_settled(build), "first sight");
    assert!(!build_settled(build), "still inside the window");
    std::thread::sleep(oxy_custom_apps::planes::read_plane_notify::GATE_SETTLE);
    assert!(build_settled(build));
    assert!(
        !build_settled(Uuid::new_v4()),
        "another build waits its own"
    );
}

/// What was stored before the `fn_read_plane` flag changed may have missed
/// an announcement, so the plane drops it the first time it looks after.
#[test]
fn a_flag_change_empties_the_plane() {
    let mut plane = Plane::new();
    let k = key();
    let now = Instant::now();
    let since = plane.generations.snapshot();
    plane
        .store
        .insert(k.clone(), Slot::new(&k, entry(b"kept"), true));
    plane.follow_flag(None);
    assert!(plane.store.get(&k, now).is_some(), "no change, kept");
    plane.follow_flag(Some(now));
    assert!(plane.store.get(&k, now).is_none(), "dropped at the change");
    assert!(
        plane
            .generations
            .moved_since(k.project_id, since, &entry(b"").read_set),
        "a run begun before the change may not store"
    );
    plane
        .store
        .insert(k.clone(), Slot::new(&k, entry(b"kept"), true));
    plane.follow_flag(Some(now));
    assert!(plane.store.get(&k, now).is_some(), "the same change once");
}

#[tokio::test]
async fn serving_waits_for_the_listener_and_attaching_starts_empty() {
    set_listener_attached(false);
    assert!(
        !serving_allowed(),
        "observe at most until the fan-out listens"
    );
    let k = key();
    put(lead(&k).await, entry(b"[1]"));
    set_listener_attached(true);
    assert!(serving_allowed());
    assert!(
        peek(&k).is_none(),
        "what was stored while nobody listened is dropped"
    );
    put(lead(&k).await, entry(b"[2]"));
    set_listener_attached(true);
    assert!(peek(&k).is_some(), "staying attached keeps the cache");
    set_listener_attached(false);
    assert!(!serving_allowed());
}
