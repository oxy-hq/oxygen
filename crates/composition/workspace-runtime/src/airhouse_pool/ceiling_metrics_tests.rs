//! The pool's call sites reach the metrics: a wait at the ceiling, a refusal,
//! a failed connect, a backpressure retry. `airhouse::metrics` pins the names
//! and labels; this pins that the connect path actually records them.
//!
//! Each test installs the real provider, so each runs in its own process
//! (nextest), and the process-wide budget is sized by that test's own ceiling.

use std::time::Duration;

use oxy_shared::airhouse_pool::AirhousePoolConfig;
use oxy_shared::errors::OxyError;
use oxy_telemetry::metrics::{MetricsConfig, init, render_prometheus};

use super::ceiling::{acquire, connect_within_budget};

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

fn ceiling_of(n: usize) -> oxy_shared::airhouse_pool::PoolCeiling {
    AirhousePoolConfig { max_live_conns: n }.ceiling()
}

#[tokio::test(start_paused = true)]
async fn a_wait_at_the_ceiling_and_its_refusal_are_recorded() {
    install();
    let ceiling = ceiling_of(1);
    let _held = acquire("k", ceiling).await.expect("a free slot");
    let refused = acquire("k", ceiling).await;
    assert!(refused.is_err(), "the second connect must be refused");

    let body = render_prometheus();
    assert!(
        body.contains(r#"oxy_airhouse_pool_ceiling_wait_seconds_count{oxy_outcome="refused"} 1"#),
        "{body}"
    );
    assert!(
        !body.contains(r#"oxy_airhouse_pool_ceiling_wait_seconds_count{oxy_outcome="ok"}"#),
        "a connect that found a free slot did not wait: {body}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_failed_connect_is_counted_once_and_a_retry_is_counted_each_time() {
    install();
    let ceiling = ceiling_of(4);

    // A hard failure: counted as an error, never retried.
    let err = connect_within_budget("k", ceiling, || async {
        Err(OxyError::DBError(
            "[SQLSTATE 28000] password authentication failed".into(),
        ))
    })
    .await;
    assert!(err.is_err());

    // At capacity for good: retried to the end of the budget, counted once.
    let err = connect_within_budget("k", ceiling, || async {
        Err(OxyError::DBError(
            "[SQLSTATE 53300] too many connections".into(),
        ))
    })
    .await;
    assert!(err.is_err());

    let body = render_prometheus();
    assert!(
        body.contains(r#"oxy_airhouse_pool_connects_total{oxy_outcome="error"} 2"#),
        "{body}"
    );
    assert!(
        body.contains("oxy_airhouse_pool_backpressure_retries_total 3"),
        "three backoffs: {body}"
    );
}
