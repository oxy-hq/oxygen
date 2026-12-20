//! Metrics for Oxy's side of Airhouse: the credential broker and the pgwire
//! connection pool (`oxy-workspace-runtime`'s `airhouse_pool`, which records
//! through this module so the names live in one place).
//!
//! Recorded through the OpenTelemetry API's **global** meter, scope `oxy`, as
//! `oxy-platform`'s pool probe is, so this crate need not depend on
//! `oxy-telemetry` (a tier-1 crate may not): the SDK exports them with the rest
//! once telemetry installs its provider. Instruments are looked up on every
//! record, never cached: the global meter is a no-op until then, and one taken
//! earlier would stay a no-op for good. Before it installs, a record goes
//! nowhere.
//!
//! **Labels are a closed set**, never an id: no tenant, workspace, user or
//! pool key. Each has at most three values, so a series count is the number of
//! metrics times three. Names and meanings: `internal-docs/airhouse-integration.md`,
//! "Metrics".

use std::time::Duration;

use opentelemetry::KeyValue;
use opentelemetry::global;

/// The meter scope every Oxy metric shares (`oxy_shared::db_pool_metrics::METER_SCOPE`).
pub const METER_SCOPE: &str = "oxy";

/// The label every outcome-split counter carries.
pub const OUTCOME_KEY: &str = "oxy.outcome";

/// Seconds a connect waited for a slot under the process ceiling. Waits that
/// end in a refusal are in the same histogram, so `_count` is every wait.
pub const CEILING_WAIT_SECONDS: &str = "oxy_airhouse_pool_ceiling_wait_seconds";
pub const CEILING_WAIT_BUCKETS: [f64; 8] = [0.01, 0.05, 0.25, 0.5, 1.0, 2.0, 3.0, 5.0];
/// Connect attempts, by `ok`, `error` or `timeout`.
pub const POOL_CONNECTS: &str = "oxy_airhouse_pool_connects_total";
/// Connects retried because the data plane answered 53300 (at capacity).
pub const POOL_BACKPRESSURE_RETRIES: &str = "oxy_airhouse_pool_backpressure_retries_total";
/// Credential lookups served from the broker's cache.
pub const BROKER_CACHE_HITS: &str = "oxy_airhouse_broker_cache_hits_total";
/// Callers that waited behind another's mint of the same key and were served
/// by what it stored.
pub const BROKER_SINGLEFLIGHT_WAITS: &str = "oxy_airhouse_broker_singleflight_waits_total";
/// Mints that reached the Admin API, by `ok` or `error`.
pub const BROKER_MINTS: &str = "oxy_airhouse_broker_mints_total";
/// Mints the Admin API rate-limited and the broker backed off and retried.
pub const BROKER_RATE_LIMIT_BACKOFFS: &str = "oxy_airhouse_broker_rate_limit_backoffs_total";
/// Expired credentials the cache dropped.
pub const BROKER_SWEEP_REMOVALS: &str = "oxy_airhouse_broker_sweep_removals_total";

/// How a connect to a tenant ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    Error,
    Timeout,
    /// The wait for a slot under the ceiling was refused.
    Refused,
}

impl Outcome {
    /// The label value. A closed set.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Error => "error",
            Self::Timeout => "timeout",
            Self::Refused => "refused",
        }
    }
}

fn count(name: &'static str, description: &'static str, n: u64, labels: &[KeyValue]) {
    if n == 0 {
        return;
    }
    global::meter(METER_SCOPE)
        .u64_counter(name)
        .with_description(description)
        .build()
        .add(n, labels);
}

fn outcome(o: Outcome) -> [KeyValue; 1] {
    [KeyValue::new(OUTCOME_KEY, o.label())]
}

/// A connect waited `waited` for a slot under the process ceiling, and got one
/// ([`Outcome::Ok`]) or was refused ([`Outcome::Refused`]). A connect that found
/// a free slot never waited and records nothing.
pub fn ceiling_wait(waited: Duration, result: Outcome) {
    global::meter(METER_SCOPE)
        .f64_histogram(CEILING_WAIT_SECONDS)
        .with_description(
            "Seconds a connect waited for a slot under the process connection ceiling",
        )
        .with_unit("s")
        .with_boundaries(CEILING_WAIT_BUCKETS.to_vec())
        .build()
        .record(waited.as_secs_f64(), &outcome(result));
}

/// One connect attempt to a tenant ended in `result`.
pub fn pool_connect(result: Outcome) {
    count(
        POOL_CONNECTS,
        "Airhouse connect attempts by outcome",
        1,
        &outcome(result),
    );
}

/// A connect was retried because the data plane answered 53300.
pub fn pool_backpressure_retry() {
    count(
        POOL_BACKPRESSURE_RETRIES,
        "Airhouse connects retried after a 53300 (data plane at capacity)",
        1,
        &[],
    );
}

pub(crate) fn broker_cache_hit() {
    count(
        BROKER_CACHE_HITS,
        "Credential lookups served from the broker's cache",
        1,
        &[],
    );
}

pub(crate) fn broker_singleflight_wait() {
    count(
        BROKER_SINGLEFLIGHT_WAITS,
        "Callers served by another caller's mint of the same key",
        1,
        &[],
    );
}

pub(crate) fn broker_mint(ok: bool) {
    let o = if ok { Outcome::Ok } else { Outcome::Error };
    count(
        BROKER_MINTS,
        "Credential mints that reached the Admin API, by outcome",
        1,
        &outcome(o),
    );
}

pub(crate) fn broker_rate_limit_backoff() {
    count(
        BROKER_RATE_LIMIT_BACKOFFS,
        "Mints the Admin API rate-limited that the broker retried after a backoff",
        1,
        &[],
    );
}

pub(crate) fn broker_sweep_removed(removed: usize) {
    count(
        BROKER_SWEEP_REMOVALS,
        "Expired credentials dropped from the broker's cache",
        removed as u64,
        &[],
    );
}

#[cfg(test)]
mod tests;
