//! The breaker's states at explicit instants (no test waits on a clock), then
//! the whole send path against real sockets.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::{
    Breakers, Budget, MAX_CONFIGURED_HOSTS, MAX_HOSTS_PER_TENANT, MAX_SHARED_HOSTS, MAX_TENANTS,
    Outcome, SendError, host_of,
};
use crate::{Deadline, builder};

const OPEN_FOR: Duration = Duration::from_secs(30);

fn breakers() -> Breakers {
    Breakers::new(3, OPEN_FOR)
}

fn fail(b: &Breakers, tenant: Budget<'_>, host: &str, times: u32, now: Instant) {
    for _ in 0..times {
        b.admit(tenant, host, now).expect("admitted while closed");
        b.record(tenant, host, Outcome::NoAnswer, now);
    }
}

#[test]
fn it_opens_after_the_failures_in_a_row_and_refuses_until_the_time_is_up() {
    let b = breakers();
    let t0 = Instant::now();
    fail(&b, Budget::Platform, "api.example:443", 2, t0);
    assert!(
        b.admit(Budget::Platform, "api.example:443", t0).is_ok(),
        "two of three: still closed"
    );
    b.record(Budget::Platform, "api.example:443", Outcome::NoAnswer, t0);
    let wait = b
        .admit(
            Budget::Platform,
            "api.example:443",
            t0 + Duration::from_secs(10),
        )
        .expect_err("open after the third");
    assert_eq!(wait, Duration::from_secs(20));
}

#[test]
fn an_answer_of_any_status_clears_the_count() {
    let b = breakers();
    let t0 = Instant::now();
    fail(&b, Budget::Platform, "h:443", 2, t0);
    b.record(Budget::Platform, "h:443", Outcome::Answered, t0);
    fail(&b, Budget::Platform, "h:443", 2, t0);
    assert!(
        b.admit(Budget::Platform, "h:443", t0).is_ok(),
        "2 + answer + 2 is not 3 in a row"
    );
    assert_eq!(b.tracked(Budget::Platform), 1);
    b.record(Budget::Platform, "h:443", Outcome::Answered, t0);
    assert_eq!(
        b.tracked(Budget::Platform),
        0,
        "a host that answers is not tracked"
    );
}

#[test]
fn a_failure_that_says_nothing_about_the_host_changes_nothing() {
    let b = breakers();
    let t0 = Instant::now();
    fail(&b, Budget::Platform, "h:443", 2, t0);
    b.record(Budget::Platform, "h:443", Outcome::Neither, t0);
    b.record(Budget::Platform, "h:443", Outcome::Neither, t0);
    assert!(b.admit(Budget::Platform, "h:443", t0).is_ok());
}

#[test]
fn when_the_time_is_up_one_trial_goes_and_the_rest_wait() {
    let b = breakers();
    let t0 = Instant::now();
    fail(&b, Budget::Platform, "h:443", 3, t0);
    let later = t0 + OPEN_FOR;
    assert!(
        b.admit(Budget::Platform, "h:443", later).is_ok(),
        "the trial"
    );
    assert!(
        b.admit(Budget::Platform, "h:443", later).is_err(),
        "a second caller waits for it"
    );
}

#[test]
fn the_trials_answer_closes_and_its_failure_reopens() {
    let b = breakers();
    let t0 = Instant::now();
    fail(&b, Budget::Platform, "up:443", 3, t0);
    fail(&b, Budget::Platform, "down:443", 3, t0);
    let later = t0 + OPEN_FOR;
    b.admit(Budget::Platform, "up:443", later).unwrap();
    b.record(Budget::Platform, "up:443", Outcome::Answered, later);
    assert!(b.admit(Budget::Platform, "up:443", later).is_ok());
    assert!(
        b.admit(Budget::Platform, "up:443", later).is_ok(),
        "closed: everyone goes"
    );

    b.admit(Budget::Platform, "down:443", later).unwrap();
    b.record(Budget::Platform, "down:443", Outcome::NoAnswer, later);
    assert_eq!(
        b.admit(Budget::Platform, "down:443", later),
        Err(OPEN_FOR),
        "open again, for the full time"
    );
}

#[test]
fn a_lost_trial_is_replaced_after_the_time() {
    let b = breakers();
    let t0 = Instant::now();
    fail(&b, Budget::Platform, "h:443", 3, t0);
    let trial = t0 + OPEN_FOR;
    b.admit(Budget::Platform, "h:443", trial).unwrap();
    // The trial's caller dropped it: nothing is recorded.
    assert!(
        b.admit(Budget::Platform, "h:443", trial + OPEN_FOR / 2)
            .is_err()
    );
    assert!(
        b.admit(Budget::Platform, "h:443", trial + OPEN_FOR).is_ok(),
        "a new trial once the lost one's time is up"
    );
}

#[test]
fn hosts_and_tenants_have_their_own_breakers() {
    let b = breakers();
    let t0 = Instant::now();
    let shared = "script.example:443";
    fail(&b, Budget::Tenant("app-a"), shared, 3, t0);
    assert!(b.admit(Budget::Tenant("app-a"), shared, t0).is_err());
    assert!(
        b.admit(Budget::Tenant("app-b"), shared, t0).is_ok(),
        "another tenant"
    );
    assert!(
        b.admit(Budget::Platform, shared, t0).is_ok(),
        "the untenanted host"
    );
    assert!(
        b.admit(Budget::Tenant("app-a"), "other:443", t0).is_ok(),
        "another host"
    );
}

#[test]
fn the_key_is_the_host_and_its_port() {
    let url = |s: &str| reqwest::Url::parse(s).unwrap();
    assert_eq!(
        host_of(&url("https://api.x.com/v1")).unwrap(),
        "api.x.com:443"
    );
    assert_eq!(
        host_of(&url("http://api.x.com/v1")).unwrap(),
        "api.x.com:80"
    );
    assert_eq!(
        host_of(&url("http://127.0.0.1:9000/")).unwrap(),
        "127.0.0.1:9000"
    );
    assert!(host_of(&url("data:text/plain,hi")).is_none());
}

#[test]
fn one_tenant_filling_its_table_leaves_the_platform_and_other_tenants_their_breakers() {
    let b = Breakers::new(1, OPEN_FOR);
    let t0 = Instant::now();
    // The review's case: one app fails fast against many ports of one host.
    for port in 0..MAX_HOSTS_PER_TENANT * 20 {
        b.record(
            Budget::Tenant("app-a"),
            &format!("attacker.example:{port}"),
            Outcome::NoAnswer,
            t0,
        );
    }
    assert_eq!(
        b.tracked(Budget::Tenant("app-a")),
        MAX_HOSTS_PER_TENANT,
        "its own budget, full"
    );

    b.record(
        Budget::Platform,
        "api.anthropic.com:443",
        Outcome::NoAnswer,
        t0,
    );
    assert!(
        b.admit(Budget::Platform, "api.anthropic.com:443", t0)
            .is_err(),
        "a real provider outage still opens the platform's breaker"
    );
    b.record(
        Budget::Tenant("app-b"),
        "slow.example:443",
        Outcome::NoAnswer,
        t0,
    );
    assert!(
        b.admit(Budget::Tenant("app-b"), "slow.example:443", t0)
            .is_err(),
        "and another app's"
    );
}

#[test]
fn configured_hosts_filling_their_table_leave_the_platform_its_breakers() {
    let b = Breakers::new(1, OPEN_FOR);
    let t0 = Instant::now();
    // The review's case: model base URLs or push endpoints on many ports of
    // a host that never answers.
    for port in 0..MAX_CONFIGURED_HOSTS * 2 {
        b.record(
            Budget::Configured,
            &format!("dead.example:{port}"),
            Outcome::NoAnswer,
            t0,
        );
    }
    assert_eq!(b.tracked(Budget::Configured), MAX_CONFIGURED_HOSTS);
    assert_eq!(b.tracked(Budget::Platform), 0, "nothing in the platform's");

    b.record(
        Budget::Platform,
        "api.github.com:443",
        Outcome::NoAnswer,
        t0,
    );
    assert!(
        b.admit(Budget::Platform, "api.github.com:443", t0).is_err(),
        "a real provider outage still opens the platform's breaker"
    );
    assert!(
        b.admit(Budget::Configured, "api.github.com:443", t0)
            .is_ok(),
        "and the budgets do not share a breaker"
    );
}

#[test]
fn a_full_table_is_not_swept_again_before_its_first_refusal_ends() {
    let b = Breakers::new(1, OPEN_FOR);
    let t0 = Instant::now();
    for n in 0..MAX_SHARED_HOSTS {
        b.record(
            Budget::Platform,
            &format!("h{n}:443"),
            Outcome::NoAnswer,
            t0,
        );
    }
    b.record(Budget::Platform, "one-more:443", Outcome::NoAnswer, t0);
    assert_eq!(
        b.tracked(Budget::Platform),
        MAX_SHARED_HOSTS,
        "full: a new host is not tracked"
    );
    assert!(
        b.admit(Budget::Platform, "one-more:443", t0).is_ok(),
        "and its calls go through"
    );
    let first_ends = b.tables().shared.full_until;
    assert_eq!(
        first_ends,
        Some(t0 + OPEN_FOR),
        "the sweep noted when room can appear"
    );

    let later = t0 + OPEN_FOR;
    b.record(Budget::Platform, "one-more:443", Outcome::NoAnswer, later);
    assert_eq!(
        b.tracked(Budget::Platform),
        1,
        "the ended refusals made room"
    );
}

#[test]
fn tenants_are_bounded_and_one_whose_hosts_answer_is_dropped() {
    let b = Breakers::new(1, OPEN_FOR);
    let t0 = Instant::now();
    b.record(Budget::Tenant("app-a"), "h:443", Outcome::NoAnswer, t0);
    assert_eq!(b.tenants(), 1);
    b.record(Budget::Tenant("app-a"), "h:443", Outcome::Answered, t0);
    assert_eq!(b.tenants(), 0, "no failing host, no table");

    for n in 0..MAX_TENANTS {
        b.record(
            Budget::Tenant(&format!("app-{n}")),
            "h:443",
            Outcome::NoAnswer,
            t0,
        );
    }
    b.record(Budget::Tenant("one-more"), "h:443", Outcome::NoAnswer, t0);
    assert_eq!(
        b.tenants(),
        MAX_TENANTS,
        "full: a new tenant is not tracked"
    );
    b.record(
        Budget::Tenant("one-more"),
        "h:443",
        Outcome::NoAnswer,
        t0 + OPEN_FOR,
    );
    assert_eq!(b.tenants(), 1, "tenants whose refusals ended made room");
}

/// A peer that counts connections and either answers every request with
/// `status` or, with `None`, never answers.
async fn peer(status: Option<u16>) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}/", listener.local_addr().expect("addr"));
    let accepted = Arc::new(AtomicUsize::new(0));
    let count = accepted.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                match status {
                    Some(code) => {
                        let head = format!(
                            "HTTP/1.1 {code} X\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                        );
                        let _ = socket.write_all(head.as_bytes()).await;
                    }
                    None => {
                        let _ = socket.read(&mut buf).await;
                    }
                }
            });
        }
    });
    (url, accepted)
}

fn client() -> reqwest::Client {
    builder(Deadline::Total(Duration::from_millis(100)))
        .build()
        .expect("client")
}

#[tokio::test]
async fn a_silent_peer_opens_the_breaker_and_then_nothing_is_sent_to_it() {
    let b = breakers();
    let (url, accepted) = peer(None).await;
    let client = client();
    for _ in 0..3 {
        let err = b
            .send(Budget::Platform, client.get(&url))
            .await
            .expect_err("silent");
        assert!(err.is_timeout(), "{err:?}");
    }
    let sent = accepted.load(Ordering::SeqCst);
    let err = b
        .send(Budget::Platform, client.get(&url))
        .await
        .expect_err("refused");
    assert!(err.is_open(), "{err:?}");
    assert!(err.retry_after().is_some());
    assert!(err.to_string().contains("circuit breaker"), "{err}");
    assert_eq!(
        accepted.load(Ordering::SeqCst),
        sent,
        "the refusal opened no connection"
    );
}

#[tokio::test]
async fn a_peer_that_answers_with_errors_never_opens_it() {
    let b = breakers();
    let (url, _) = peer(Some(503)).await;
    let client = client();
    for _ in 0..10 {
        let res = b
            .send(Budget::Platform, client.get(&url))
            .await
            .expect("answered");
        assert_eq!(res.status().as_u16(), 503);
    }
}

#[tokio::test]
async fn one_tenants_silent_endpoint_leaves_another_tenants_calls_alone() {
    let b = breakers();
    let (url, _) = peer(None).await;
    let client = client();
    for _ in 0..3 {
        let _ = b.send(Budget::Tenant("app-a"), client.get(&url)).await;
    }
    let refused = b
        .send(Budget::Tenant("app-a"), client.get(&url))
        .await
        .expect_err("open");
    assert!(refused.is_open());
    let sent = b
        .send(Budget::Tenant("app-b"), client.get(&url))
        .await
        .expect_err("silent");
    assert!(
        matches!(sent, SendError::Request(ref e) if e.is_timeout()),
        "app-b's call was sent: {sent:?}"
    );
}
