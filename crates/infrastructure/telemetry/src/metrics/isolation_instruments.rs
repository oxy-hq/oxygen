//! The isolation port's instruments (`internal-docs/isolation-port.md`):
//! each acquire and how it ended, how long a granted one waited, and each
//! call the model proxy forwarded, by whether the provider answered it.
//!
//! The port logs the same events (target `isolation_usage`) with their owner;
//! these are the counts an alert reads, since alerting here runs on
//! VictoriaMetrics, not on logs. Labels are the profile (a short list from
//! `OXY_ISOLATION_PROFILES`) and closed result sets, never an org or a run.
//! Recorded only through the `isolation_*` functions in [`super::record`].

use opentelemetry::metrics::{Counter, Histogram, Meter, UpDownCounter};

use super::instruments::counter;

/// Seconds buckets for an acquire: a warm sandbox answers in about 0.1s, a
/// cold one in tens of seconds, and the port gives up at two minutes.
const ACQUIRE_BUCKETS: &[f64] = &[0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0, 120.0];

/// The isolation port's synchronous instruments.
pub struct IsolationInstruments {
    /// `oxy.isolation.acquires` — acquires, by `oxy.profile` and
    /// `oxy.result` (`granted`, `refused`). A refusal fails the run that
    /// asked: alert on any.
    pub acquires: Counter<u64>,
    /// `oxy.isolation.acquire.duration` — how long a granted acquire waited,
    /// by `oxy.profile`. A warm pool keeps it near 0.1s.
    pub acquire_duration: Histogram<f64>,
    /// `oxy.isolation.proxy.calls` — model calls the proxy forwarded, by
    /// `oxy.result` (`ok`, `refused`: the provider answered non-2xx). A run of
    /// refusals is a bad key or a provider outage.
    pub proxy_calls: Counter<u64>,
    /// `oxy.isolation.proxy.busy` — requests the proxy turned away with a 429
    /// because every slot (`OXY_ISOLATION_PROXY_MAX_IN_FLIGHT`) was taken.
    /// Any is a sign to raise the setting or add workers.
    pub proxy_busy: Counter<u64>,
    /// `oxy.isolation.envs.held` — isolated environments this process holds
    /// now, by `oxy.profile`. Summed over the workers, it is the sandboxes in
    /// use: what to compare with the namespace quota and the warm pools.
    pub envs_held: UpDownCounter<i64>,
}

impl IsolationInstruments {
    pub(super) fn new(meter: &Meter) -> Self {
        Self {
            acquires: counter(
                meter,
                "oxy.isolation.acquires",
                "Isolated environment acquires, by profile and result (granted, refused).",
                "{acquire}",
            ),
            acquire_duration: meter
                .f64_histogram("oxy.isolation.acquire.duration")
                .with_description("Time a granted isolated environment acquire waited, by profile.")
                .with_unit("s")
                .with_boundaries(ACQUIRE_BUCKETS.to_vec())
                .build(),
            proxy_calls: counter(
                meter,
                "oxy.isolation.proxy.calls",
                "Model calls the isolation model proxy forwarded, by result (ok, refused: the \
                 provider answered non-2xx).",
                "{call}",
            ),
            proxy_busy: counter(
                meter,
                "oxy.isolation.proxy.busy",
                "Requests the isolation model proxy turned away because every in-flight slot \
                 was taken.",
                "{request}",
            ),
            envs_held: meter
                .i64_up_down_counter("oxy.isolation.envs.held")
                .with_description("Isolated environments this process holds now, by profile.")
                .with_unit("{environment}")
                .build(),
        }
    }
}
