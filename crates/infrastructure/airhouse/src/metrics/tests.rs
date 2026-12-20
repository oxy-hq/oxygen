//! The metrics reach the real provider under the names the docs promise, with
//! the labels they promise and no others.

use std::time::Duration;

use oxy_telemetry::metrics::{MetricsConfig, init, render_prometheus};
use serial_test::serial;

use super::*;

fn lines<'a>(body: &'a str, prefix: &str) -> Vec<&'a str> {
    body.lines().filter(|l| l.starts_with(prefix)).collect()
}

fn value(body: &str, series: &str) -> f64 {
    lines(body, series)
        .first()
        .and_then(|l| l.rsplit(' ').next())
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| panic!("no series {series} in:\n{body}"))
}

#[test]
#[serial]
fn every_airhouse_metric_renders_with_its_promised_name_and_labels() {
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

    ceiling_wait(Duration::from_millis(300), Outcome::Ok);
    ceiling_wait(Duration::from_secs(3), Outcome::Refused);
    pool_connect(Outcome::Ok);
    pool_connect(Outcome::Ok);
    pool_connect(Outcome::Timeout);
    pool_connect(Outcome::Error);
    pool_backpressure_retry();
    broker_cache_hit();
    broker_singleflight_wait();
    broker_mint(true);
    broker_mint(false);
    broker_rate_limit_backoff();
    broker_sweep_removed(3);
    broker_sweep_removed(0);
    let body = render_prometheus();

    assert_eq!(
        value(
            &body,
            r#"oxy_airhouse_pool_ceiling_wait_seconds_count{oxy_outcome="ok"}"#
        ),
        1.0,
        "{body}"
    );
    assert_eq!(
        value(
            &body,
            r#"oxy_airhouse_pool_ceiling_wait_seconds_count{oxy_outcome="refused"}"#
        ),
        1.0,
        "{body}"
    );
    let waited = value(
        &body,
        r#"oxy_airhouse_pool_ceiling_wait_seconds_sum{oxy_outcome="refused"}"#,
    );
    assert!(
        (waited - 3.0).abs() < 1e-9,
        "the sum is the wait's time: {waited}"
    );
    assert!(
        body.contains(r#"oxy_airhouse_pool_connects_total{oxy_outcome="ok"} 2"#),
        "{body}"
    );
    assert!(
        body.contains(r#"oxy_airhouse_pool_connects_total{oxy_outcome="timeout"} 1"#),
        "{body}"
    );
    assert!(
        body.contains(r#"oxy_airhouse_pool_connects_total{oxy_outcome="error"} 1"#),
        "{body}"
    );
    for (name, want) in [
        ("oxy_airhouse_pool_backpressure_retries_total", 1.0),
        ("oxy_airhouse_broker_cache_hits_total", 1.0),
        ("oxy_airhouse_broker_singleflight_waits_total", 1.0),
        ("oxy_airhouse_broker_rate_limit_backoffs_total", 1.0),
        ("oxy_airhouse_broker_sweep_removals_total", 3.0),
    ] {
        assert_eq!(value(&body, name), want, "{name}\n{body}");
    }
    assert!(
        body.contains(r#"oxy_airhouse_broker_mints_total{oxy_outcome="ok"} 1"#)
            && body.contains(r#"oxy_airhouse_broker_mints_total{oxy_outcome="error"} 1"#),
        "{body}"
    );
}

/// An id in a label is how a metric becomes a bill. Every airhouse series
/// carries `oxy_outcome` or nothing.
#[test]
#[serial]
fn no_airhouse_series_carries_a_label_but_the_outcome() {
    ceiling_wait(Duration::from_millis(1), Outcome::Ok);
    pool_connect(Outcome::Error);
    broker_mint(false);
    let body = render_prometheus();
    for line in body
        .lines()
        .filter(|l| l.starts_with("oxy_airhouse_") && l.contains('{'))
    {
        let labels = line.split('{').nth(1).unwrap().split('}').next().unwrap();
        for pair in labels.split(',') {
            let key = pair.split('=').next().unwrap();
            assert!(
                matches!(
                    key,
                    "oxy_outcome" | "le" | "otel_scope_name" | "otel_scope_version"
                ),
                "unexpected label {key} on {line}"
            );
        }
    }
}

#[test]
fn an_outcome_is_one_of_a_fixed_set() {
    let all = [
        Outcome::Ok,
        Outcome::Error,
        Outcome::Timeout,
        Outcome::Refused,
    ];
    let labels: std::collections::HashSet<_> = all.iter().map(|o| o.label()).collect();
    assert_eq!(labels.len(), all.len());
}
