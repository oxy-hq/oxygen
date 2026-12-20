//! The custom-app resolution cache's broadcast counter: one line per cache
//! drop this process announced to the other servers, or heard from them.
//! Beside [`super::skew_instruments`] like the other small sets. No org or app
//! label, so it spends none of the label budget.

use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Meter};

use super::instruments::counter;
use super::with_instruments;

/// What happened to one cache drop on its way between servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BroadcastOutcome {
    /// This process sent it as a `NOTIFY`.
    Sent,
    /// The `NOTIFY` failed; the 60 s TTL covers the other servers.
    Failed,
    /// It never left the process: queued before the sender started, or the
    /// queue was full.
    Dropped,
    /// Another server's drop arrived and was applied here.
    Received,
    /// This process heard its own drop back and applied nothing: the round
    /// trip through Postgres works. A server whose `echoed` falls behind its
    /// `sent` is not hearing the channel.
    Echoed,
}

impl BroadcastOutcome {
    /// The `outcome` label value.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Sent => "sent",
            Self::Failed => "failed",
            Self::Dropped => "dropped",
            Self::Received => "received",
            Self::Echoed => "echoed",
        }
    }
}

/// The resolution cache broadcast's instruments.
pub struct AppCacheInstruments {
    /// `oxy.custom_app.cache.broadcast`, by `outcome`.
    pub broadcast: Counter<u64>,
}

impl AppCacheInstruments {
    pub(super) fn new(meter: &Meter) -> Self {
        Self {
            broadcast: counter(
                meter,
                "oxy.custom_app.cache.broadcast",
                "Custom-app resolution cache drops sent to or received from the other \
                 servers, by outcome (sent, failed, dropped, received, echoed).",
                "{drop}",
            ),
        }
    }
}

/// One cache drop's outcome.
pub fn record_cache_broadcast(outcome: BroadcastOutcome) {
    with_instruments(|i| {
        i.app_cache
            .broadcast
            .add(1, &[KeyValue::new("outcome", outcome.label())]);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Recording with no meter provider installed is a no-op, not a panic.
    #[test]
    fn recording_without_a_provider_is_a_noop() {
        for outcome in [
            BroadcastOutcome::Sent,
            BroadcastOutcome::Failed,
            BroadcastOutcome::Dropped,
            BroadcastOutcome::Received,
            BroadcastOutcome::Echoed,
        ] {
            record_cache_broadcast(outcome);
        }
    }

    /// The label values are the ones the metrics doc lists.
    #[test]
    fn the_labels_are_the_documented_ones() {
        let labels: Vec<_> = [
            BroadcastOutcome::Sent,
            BroadcastOutcome::Failed,
            BroadcastOutcome::Dropped,
            BroadcastOutcome::Received,
            BroadcastOutcome::Echoed,
        ]
        .map(BroadcastOutcome::label)
        .to_vec();
        assert_eq!(labels, ["sent", "failed", "dropped", "received", "echoed"]);
    }
}
