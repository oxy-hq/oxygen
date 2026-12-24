//! The broker's call sites reach the metrics: a mint, a hit, a wait behind
//! another caller's mint, a failed mint, and a sweep. Each test installs the
//! real provider, so it runs in its own process (nextest).

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use oxy_telemetry::metrics::{MetricsConfig, init, render_prometheus};
use tokio::sync::Notify;
use uuid::Uuid;

use super::{AirhouseTokenBroker, BrokerError, CacheKey};
use crate::admin::{AirhouseAdminClient, EphemeralCredential, UserRole};

fn install() {
    let problems = init(
        &MetricsConfig {
            sdk_disabled: false,
            otlp_enabled: false,
            otlp_endpoint: None,
            export_interval: Duration::from_secs(60),
        },
        opentelemetry_sdk::Resource::builder_empty().build(),
    );
    assert!(problems.is_empty(), "{problems:?}");
}

fn broker() -> Arc<AirhouseTokenBroker> {
    Arc::new(AirhouseTokenBroker::new(
        AirhouseAdminClient::new("http://127.0.0.1:9", "tok"),
        crate::platform::InstalledPlatformDb::shared(),
    ))
}

fn key(n: u128) -> CacheKey {
    (Uuid::from_u128(n), format!("user:{n}"), UserRole::Reader)
}

fn cred(expires_at: DateTime<Utc>) -> EphemeralCredential {
    EphemeralCredential {
        username: "eph".into(),
        password: "tk".into(),
        tenant: "acme".into(),
        role: "reader".into(),
        expires_at,
        service_account_id: "sa".into(),
        write_schemas: None,
        shared_session: false,
        uncached_reads: false,
        read_only: false,
        quack_token: None,
    }
}

fn line(body: &str, series: &str) -> bool {
    body.lines().any(|l| l == series)
}

#[tokio::test(flavor = "current_thread")]
async fn a_mint_a_hit_a_failure_and_a_sweep_are_each_recorded() {
    install();
    let broker = broker();
    let hour = Utc::now() + chrono::Duration::hours(1);

    // Miss then hit.
    broker
        .cached_or_mint(key(1), || async { Ok(cred(hour)) })
        .await
        .unwrap();
    broker
        .cached_or_mint(key(1), || async { Ok(cred(hour)) })
        .await
        .unwrap();
    // A failed mint.
    let failed = broker
        .cached_or_mint(key(2), || async {
            Err(BrokerError::TenantNotFound(Uuid::nil()))
        })
        .await;
    assert!(failed.is_err());
    // An entry that has expired, swept by the next fill.
    broker.cache.write().await.insert(
        key(3),
        super::CacheEntry {
            cred: cred(Utc::now() - chrono::Duration::hours(1)),
        },
    );
    broker
        .cached_or_mint(key(4), || async { Ok(cred(hour)) })
        .await
        .unwrap();

    let body = render_prometheus();
    assert!(
        line(
            &body,
            r#"oxy_airhouse_broker_mints_total{oxy_outcome="ok"} 2"#
        ),
        "{body}"
    );
    assert!(
        line(
            &body,
            r#"oxy_airhouse_broker_mints_total{oxy_outcome="error"} 1"#
        ),
        "{body}"
    );
    assert!(
        line(&body, "oxy_airhouse_broker_cache_hits_total 1"),
        "{body}"
    );
    assert!(
        line(&body, "oxy_airhouse_broker_sweep_removals_total 1"),
        "{body}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_caller_served_by_another_s_mint_is_a_singleflight_wait() {
    install();
    let broker = broker();
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let hour = Utc::now() + chrono::Duration::hours(1);

    let leader = {
        let (broker, started, release) = (broker.clone(), started.clone(), release.clone());
        tokio::spawn(async move {
            broker
                .cached_or_mint(key(1), || async move {
                    started.notify_one();
                    release.notified().await;
                    Ok(cred(hour))
                })
                .await
        })
    };
    started.notified().await;
    let follower = {
        let broker = broker.clone();
        tokio::spawn(async move {
            broker
                .cached_or_mint(key(1), || async { Ok(cred(hour)) })
                .await
        })
    };
    for _ in 0..40 {
        tokio::task::yield_now().await;
    }
    release.notify_one();
    leader.await.unwrap().unwrap();
    follower.await.unwrap().unwrap();

    let body = render_prometheus();
    assert!(
        line(&body, "oxy_airhouse_broker_singleflight_waits_total 1"),
        "{body}"
    );
    assert!(
        line(
            &body,
            r#"oxy_airhouse_broker_mints_total{oxy_outcome="ok"} 1"#
        ),
        "{body}"
    );
}

/// A 429 from the Admin API is backed off and retried, once per backoff, and
/// each backoff is counted; the mint that follows is a success.
#[tokio::test]
async fn each_rate_limit_backoff_is_counted() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    install();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/admin/v1/tenants/acme/tokens"))
        .respond_with(ResponseTemplate::new(429).set_body_string("slow down"))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/admin/v1/tenants/acme/tokens"))
        .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
            "username": "eph", "password": "tk", "tenant": "acme", "role": "reader",
            "expires_at": (Utc::now() + chrono::Duration::hours(1)).to_rfc3339(),
            "service_account_id": "sa",
        })))
        .mount(&server)
        .await;

    let broker = Arc::new(AirhouseTokenBroker::new(
        AirhouseAdminClient::new(&server.uri(), "tok"),
        crate::platform::InstalledPlatformDb::shared(),
    ));
    let subject = super::BrokerSubject::User(Uuid::nil());
    broker
        .mint_with_retry(
            "acme",
            "sa-bearer",
            &subject,
            UserRole::Reader,
            Duration::from_secs(60),
        )
        .await
        .expect("the third try succeeds");

    let body = render_prometheus();
    assert!(
        line(&body, "oxy_airhouse_broker_rate_limit_backoffs_total 2"),
        "{body}"
    );
}
