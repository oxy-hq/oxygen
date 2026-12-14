use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, HeaderValue, StatusCode, header::RETRY_AFTER};

use super::{Key, MAX_ENDPOINTS_PER_CLIENT, Strikes, guard, guarded, key};

const WINDOW: Duration = Duration::from_secs(60);

fn headers_from(xff: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert("x-forwarded-for", HeaderValue::from_str(xff).unwrap());
    h
}

/// Past the limit a pair is refused for the rest of its window, and the
/// answer says how long is left.
#[test]
fn a_pair_over_its_failures_is_refused_until_its_window_ends() {
    let strikes = Strikes::new(3, WINDOW);
    let t0 = Instant::now();
    let k = &Key::new("1.2.3.4", 1);
    assert_eq!(strikes.refused(k, t0), None);
    assert!(!strikes.strike(k, t0));
    assert!(!strikes.strike(k, t0 + Duration::from_secs(1)));
    assert_eq!(
        strikes.refused(k, t0 + Duration::from_secs(1)),
        None,
        "two of three"
    );
    assert!(
        strikes.strike(k, t0 + Duration::from_secs(2)),
        "the third reaches it"
    );
    assert_eq!(strikes.refused(k, t0 + Duration::from_secs(2)), Some(58));
    assert_eq!(
        strikes.refused(k, t0 + Duration::from_millis(59_700)),
        Some(1)
    );
    assert_eq!(strikes.refused(k, t0 + WINDOW), None, "a new window");
}

/// A strike after the window has ended starts a new count from one.
#[test]
fn a_new_window_counts_from_one() {
    let strikes = Strikes::new(2, WINDOW);
    let t0 = Instant::now();
    let k = &Key::new("k", 1);
    strikes.strike(k, t0);
    strikes.strike(k, t0);
    assert!(strikes.refused(k, t0).is_some());
    let later = t0 + WINDOW + Duration::from_secs(1);
    assert!(!strikes.strike(k, later), "one strike in the new window");
    assert_eq!(strikes.refused(k, later), None);
}

/// The endpoint is part of the key: a provider address failing one app's
/// webhook still reaches every other app's.
#[test]
fn one_failing_endpoint_does_not_refuse_the_same_address_elsewhere() {
    let strikes = Strikes::new(1, WINDOW);
    let t0 = Instant::now();
    let provider = headers_from("203.0.113.9");
    let stale = key(&provider, &["acme", "shop", "orders"]).unwrap();
    let healthy = key(&provider, &["globex", "pos", "orders"]).unwrap();
    strikes.strike(&stale, t0);
    assert!(strikes.refused(&stale, t0).is_some());
    assert_eq!(strikes.refused(&healthy, t0), None);
}

/// The client is the last forwarded hop: a caller cannot pick a fresh key by
/// writing its own first hop. Segments are kept apart, so two paths that join
/// to the same text are two keys.
#[test]
fn the_key_is_the_last_hop_and_keeps_segments_apart() {
    let lb = headers_from("10.0.0.1");
    let a = key(&headers_from("6.6.6.6, 10.0.0.1"), &["o", "a", "f"]);
    let b = key(&headers_from("7.7.7.7, 10.0.0.1"), &["o", "a", "f"]);
    assert_eq!(a, b, "the spoofable first hop is not the client");
    assert_ne!(key(&lb, &["ab", "c"]), key(&lb, &["a", "bc"]));
}

/// With no client address every sender would share one key, so anyone could
/// spend it and get the real provider refused: there is no key, and no brake.
#[test]
fn no_client_address_is_no_key() {
    assert_eq!(key(&HeaderMap::new(), &["acme", "shop", "orders"]), None);
}

/// The path is hashed, not stored: a sender choosing a long path stores a
/// key no longer than a short one's.
#[test]
fn a_long_path_does_not_make_a_long_key() {
    let h = headers_from("203.0.113.9");
    let long = "x".repeat(8 * 1024);
    let short = key(&h, &["a", "b", "c"]).unwrap();
    let huge = key(&h, &[&long, &long, &long]).unwrap();
    assert_eq!(huge.client, short.client, "only the address is text");
    assert_ne!(huge.endpoint, short.endpoint);
}

/// A full map does not grow: a new pair goes uncounted unless a sweep frees
/// room, and a pair already counted keeps counting.
#[test]
fn a_full_map_does_not_grow() {
    let strikes = Strikes::with_capacity(1, WINDOW, 2);
    let t0 = Instant::now();
    let (a, b, c) = (Key::new("a", 1), Key::new("b", 1), Key::new("c", 1));
    strikes.strike(&a, t0);
    strikes.strike(&b, t0);
    assert!(!strikes.strike(&c, t0), "no room: uncounted");
    assert_eq!(strikes.len(), 2);
    assert_eq!(strikes.refused(&c, t0), None);
    assert!(strikes.refused(&a, t0).is_some(), "a is still counted");
    // Once the old windows end, a sweep on the full map makes room.
    let later = t0 + WINDOW + Duration::from_secs(1);
    assert!(strikes.strike(&c, later));
    assert_eq!(strikes.len(), 1);
    assert!(strikes.refused(&c, later).is_some());
}

/// A full map whose sweep freed nothing is not swept again for every new
/// pair: it waits until its oldest window can have ended, so a flood of new
/// pairs against a full map costs a lookup each.
#[test]
fn a_full_map_is_not_rescanned_until_room_can_open() {
    let strikes = Strikes::with_capacity(1, WINDOW, 2);
    let t0 = Instant::now();
    strikes.strike(&Key::new("a", 1), t0);
    strikes.strike(&Key::new("b", 1), t0 + Duration::from_secs(10));
    let swept = strikes.sweeps();
    for i in 0..1_000 {
        let at = t0 + Duration::from_secs(20) + Duration::from_millis(i);
        assert!(!strikes.strike(&Key::new("new", i), at));
    }
    assert_eq!(strikes.sweeps(), swept + 1, "one sweep, then none");
    // Just before a's window ends, still no room and still no sweep.
    assert!(!strikes.strike(&Key::new("c", 1), t0 + Duration::from_millis(59_999)));
    assert_eq!(strikes.sweeps(), swept + 1);
    // Once it has, the next new pair sweeps and takes its place.
    assert!(strikes.strike(&Key::new("c", 1), t0 + WINDOW));
    assert_eq!(strikes.sweeps(), swept + 2);
    assert_eq!(strikes.len(), 2);
}

/// One address spraying fresh paths fills only its own share of the map:
/// past [`MAX_ENDPOINTS_PER_CLIENT`] its new endpoints go uncounted, and
/// another sender is still counted and braked.
#[test]
fn one_address_cannot_fill_the_map() {
    let strikes = Strikes::new(1, WINDOW);
    let t0 = Instant::now();
    for e in 0..10_000u64 {
        strikes.strike(&Key::new("6.6.6.6", e), t0);
    }
    assert_eq!(strikes.len(), MAX_ENDPOINTS_PER_CLIENT);
    let honest = Key::new("203.0.113.9", 7);
    assert!(strikes.strike(&honest, t0));
    assert!(strikes.refused(&honest, t0).is_some());
    // The address's endpoints already counted are still braked.
    assert!(strikes.refused(&Key::new("6.6.6.6", 0), t0).is_some());
    // Its share frees as its windows end.
    let later = t0 + WINDOW;
    assert!(strikes.strike(&Key::new("6.6.6.6", 10_000), later));
}

/// The handler's entry point runs a request with no client address
/// unguarded, however often it fails.
#[tokio::test]
async fn without_a_client_address_nothing_is_refused() {
    for _ in 0..100 {
        let r = guard(None, async {
            Err((StatusCode::UNAUTHORIZED, "signature mismatch".to_string()))
        })
        .await;
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    }
}

/// A sweep drops what has expired and keeps what still refuses.
#[test]
fn a_sweep_keeps_only_current_windows() {
    let strikes = Strikes::new(1, WINDOW);
    let t0 = Instant::now();
    strikes.strike(&Key::new("old", 1), t0);
    strikes.strike(&Key::new("new", 1), t0 + Duration::from_secs(30));
    strikes.sweep(t0 + Duration::from_secs(61));
    assert_eq!(strikes.len(), 1);
    assert!(
        strikes
            .refused(&Key::new("new", 1), t0 + Duration::from_secs(61))
            .is_some()
    );
}

/// The property the brake exists for: once a pair is refused, the delivery
/// (which reads the database) is not run at all. Only `4xx` is a strike: a
/// verified delivery and our own `5xx` are not charged.
#[tokio::test]
async fn a_refused_request_never_runs_the_delivery() {
    let strikes = Strikes::new(2, WINDOW);
    let runs = AtomicU32::new(0);
    let deliver = |answer: Result<StatusCode, (StatusCode, String)>| {
        let runs = &runs;
        async move {
            runs.fetch_add(1, Ordering::SeqCst);
            answer
        }
    };
    let k = &Key::new("1.2.3.4", 1);

    // Neither a 202 nor a 500 is a strike.
    for _ in 0..5 {
        let r = guarded(&strikes, k, deliver(Ok(StatusCode::ACCEPTED))).await;
        assert_eq!(r.status(), StatusCode::ACCEPTED);
        let r = guarded(
            &strikes,
            k,
            deliver(Err((StatusCode::INTERNAL_SERVER_ERROR, "db".into()))),
        )
        .await;
        assert_eq!(r.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
    assert_eq!(runs.load(Ordering::SeqCst), 10);

    // Two 401s reach the limit.
    for _ in 0..2 {
        let r = guarded(
            &strikes,
            k,
            deliver(Err((StatusCode::UNAUTHORIZED, "signature mismatch".into()))),
        )
        .await;
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    }
    assert_eq!(runs.load(Ordering::SeqCst), 12);

    // Refused unread, even a delivery that would have verified.
    let r = guarded(&strikes, k, deliver(Ok(StatusCode::ACCEPTED))).await;
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    let retry: u64 = r.headers()[RETRY_AFTER].to_str().unwrap().parse().unwrap();
    assert!((1..=60).contains(&retry), "{retry}");
    assert_eq!(runs.load(Ordering::SeqCst), 12, "the delivery was not run");
}

/// A 404 is a strike too: a deleted app's provider retrying is quieted for
/// that endpoint only.
#[tokio::test]
async fn a_not_found_is_a_strike() {
    let strikes = Strikes::new(1, WINDOW);
    let k = &Key::new("k", 1);
    let r = guarded(&strikes, k, async {
        Err((StatusCode::NOT_FOUND, "no such webhook".to_string()))
    })
    .await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    let r = guarded(&strikes, k, async { Ok(StatusCode::ACCEPTED) }).await;
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
}
