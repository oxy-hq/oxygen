//! The two relays' health gauges: the OLTP change stream's and the app
//! events outbox's. Each reads an atomic the relay's sweep publishes
//! ([`super::sources::publish_oltp_changes_sweep`],
//! [`super::sources::publish_app_events_sweep`]); see the relay health
//! section of [`super::sources`] for why only one replica's values are
//! current at a time, and the `max` an alert takes for it.
//!
//! The names are fixed: alert rules in the infrastructure repo query them as
//! `oxy_oltp_changes_*` and `oxy_app_events_*` (a `s` unit appends
//! `_seconds`; an annotation unit like `{org}` appends nothing).

use std::sync::atomic::{AtomicU64, Ordering};

use opentelemetry::metrics::Meter;

use super::instruments::ObservableHandle;
use super::sources;

/// One `u64` gauge reading `source`.
fn gauge(
    meter: &Meter,
    name: &'static str,
    unit: &'static str,
    description: &'static str,
    source: &'static AtomicU64,
) -> ObservableHandle {
    ObservableHandle::U64(
        meter
            .u64_observable_gauge(name)
            .with_description(description)
            .with_unit(unit)
            .with_callback(move |observer| observer.observe(source.load(Ordering::Relaxed), &[]))
            .build(),
    )
}

/// Register the relays' gauges.
pub(super) fn observables(meter: &Meter) -> Vec<ObservableHandle> {
    vec![
        gauge(
            meter,
            "oxy.oltp_changes.sweep.last_run_timestamp",
            "s",
            "Unix time this process last completed an OLTP change stream sweep; 0 before any. \
             One replica sweeps per interval: alert on time() - max() across replicas.",
            &sources::OLTP_CHANGES_SWEEP_LAST_RUN,
        ),
        gauge(
            meter,
            "oxy.oltp_changes.oldest_wait",
            "s",
            "Longest wait of a due production change stream mark with changes waiting, as of \
             this process's last sweep; 0 when none. Take max across replicas that swept lately.",
            &sources::OLTP_CHANGES_OLDEST_WAIT,
        ),
        gauge(
            meter,
            "oxy.oltp_changes.stale_orgs",
            "{org}",
            "Production change stream marks this process's last sweep judged stale \
             (oltp_changes_stale). Take max across replicas that swept lately.",
            &sources::OLTP_CHANGES_STALE_ORGS,
        ),
        gauge(
            meter,
            "oxy.oltp_changes.failing_orgs",
            "{org}",
            "Production change stream marks backed off after a failed pass, as of this \
             process's last sweep. Take max across replicas that swept lately.",
            &sources::OLTP_CHANGES_FAILING_ORGS,
        ),
        gauge(
            meter,
            "oxy.oltp_changes.held_tables",
            "{table}",
            "Production change stream holds (a table, or a writer's whole stream, the relay \
             stopped shipping), as of this process's last sweep. Take max across replicas \
             that swept lately.",
            &sources::OLTP_CHANGES_HELD_TABLES,
        ),
        gauge(
            meter,
            "oxy.app_events.sweep.last_run_timestamp",
            "s",
            "Unix time this process last completed an app events relay sweep; 0 before any. \
             One replica sweeps per interval: alert on time() - max() across replicas.",
            &sources::APP_EVENTS_SWEEP_LAST_RUN,
        ),
        gauge(
            meter,
            "oxy.app_events.outbox.oldest_wait",
            "s",
            "Longest wait of a due app events outbox mark, any relayed environment, as of this \
             process's last sweep; 0 when none. Take max across replicas that swept lately.",
            &sources::APP_EVENTS_OUTBOX_OLDEST_WAIT,
        ),
        gauge(
            meter,
            "oxy.app_events.outbox.stale_orgs",
            "{org}",
            "App events outbox marks this process's last sweep logged app_events_outbox_stale \
             for. Take max across replicas that swept lately.",
            &sources::APP_EVENTS_OUTBOX_STALE_ORGS,
        ),
    ]
}
