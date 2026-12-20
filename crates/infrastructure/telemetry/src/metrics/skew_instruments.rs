//! The skew fallback's counter: a request for a content-hashed asset the live
//! build lacked, answered from an earlier build the environment served (`hit`)
//! or not (`miss`). Beside [`super::instruments`] like the other small sets.
//! No org or app label, so it spends none of the label budget; the serve
//! path's `tracing::debug!` on a hit names the app.

use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Meter};

use super::instruments::counter;
use super::with_instruments;

/// The skew fallback's instruments.
pub struct SkewInstruments {
    /// `oxy.custom_app.asset.skew_fallback`, by `outcome` (`hit`, `miss`).
    pub fallback: Counter<u64>,
}

impl SkewInstruments {
    pub(super) fn new(meter: &Meter) -> Self {
        Self {
            fallback: counter(
                meter,
                "oxy.custom_app.asset.skew_fallback",
                "Lookups for a content-hashed asset the live build lacked, in earlier builds \
                 the environment served, by outcome (hit, miss).",
                "{lookup}",
            ),
        }
    }
}

/// One fallback lookup for a qualifying path: `hit` when an earlier build
/// answered, `miss` when none had it.
pub fn record_skew_fallback(hit: bool) {
    with_instruments(|i| {
        i.skew.fallback.add(
            1,
            &[KeyValue::new("outcome", if hit { "hit" } else { "miss" })],
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Recording with no meter provider installed is a no-op, not a panic.
    #[test]
    fn recording_without_a_provider_is_a_noop() {
        record_skew_fallback(true);
        record_skew_fallback(false);
    }
}
