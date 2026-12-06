//! The Oxy Function read plane's instruments
//! (`internal-docs/custom-app-function-read-plane.md`): what each lookup did,
//! what observe mode found, why a result was not stored, what writes
//! invalidated, how big the cache is, and how long the viewer's facts took.
//!
//! Beside [`super::instruments`] rather than in it, like the relays' gauges,
//! so the plane's instruments read as one set. Recorded only through the
//! `read_plane_*` functions in [`super::record`]. No org or app label: the
//! questions these answer (is the plane right, is it worth it) are
//! fleet-wide, and the mismatch log line carries the identifiers.

use std::sync::atomic::Ordering;

use opentelemetry::metrics::{Counter, Histogram, Meter};

use super::instruments::{ObservableHandle, counter};
use super::sources;

/// Seconds buckets for resolving a viewer's facts before a lookup: one or two
/// indexed reads, so the resolution is in milliseconds, with a tail that
/// separates "slow" from "the database is struggling".
const VIEWER_FACTS_BUCKETS: &[f64] = &[
    0.0005, 0.001, 0.0025, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0,
];

/// The read plane's synchronous instruments.
pub struct ReadPlaneInstruments {
    /// `oxy.custom_app.read_plane.lookups` — route calls to a `reactive`
    /// function, by `oxy.mode` (`off`, `observe`, `serve`) and `oxy.result`
    /// (the `x-oxy-fn-cache` value without its reason).
    pub lookups: Counter<u64>,
    /// `oxy.custom_app.read_plane.observe` — observe-mode comparisons, by
    /// `oxy.verdict` (`match`, `mismatch`). The mismatch share is what moves
    /// an org from observe to serve.
    pub observe: Counter<u64>,
    /// `oxy.custom_app.read_plane.uncacheable` — results not stored, by
    /// `oxy.reason` (`oxy_shared::read_plane::Uncacheable::code`).
    pub uncacheable: Counter<u64>,
    /// `oxy.custom_app.read_plane.invalidations` — invalidations applied, by
    /// `oxy.source` (what wrote) and `oxy.scope` (`relations`, `project`,
    /// `lake`).
    pub invalidations: Counter<u64>,
    /// `oxy.custom_app.read_plane.viewer_facts.duration` — resolving the
    /// viewer's facts, which a lookup needs before it can key anything.
    pub viewer_facts_duration: Histogram<f64>,
}

impl ReadPlaneInstruments {
    pub(super) fn new(meter: &Meter) -> Self {
        Self {
            lookups: counter(
                meter,
                "oxy.custom_app.read_plane.lookups",
                "Route calls to a reactive Oxy Function, by the org's read-plane mode and what \
                 the lookup did (hit, miss, revalidated, bypass, observe-match, \
                 observe-mismatch, uncacheable, off).",
                "{lookup}",
            ),
            observe: counter(
                meter,
                "oxy.custom_app.read_plane.observe",
                "Observe-mode comparisons of a stored result with a fresh run, by verdict \
                 (match, mismatch). Every mismatch also logs fn_read_plane_mismatch.",
                "{comparison}",
            ),
            uncacheable: counter(
                meter,
                "oxy.custom_app.read_plane.uncacheable",
                "Reactive results not stored, by the reason the run gave (sql_unsure, \
                 external_fetch, too_large, …).",
                "{result}",
            ),
            invalidations: counter(
                meter,
                "oxy.custom_app.read_plane.invalidations",
                "Invalidations this process applied to its result cache, by what wrote and \
                 how wide (relations, project, lake).",
                "{invalidation}",
            ),
            viewer_facts_duration: meter
                .f64_histogram("oxy.custom_app.read_plane.viewer_facts.duration")
                .with_description(
                    "Time to resolve the caller's facts (roles, teams, reach, ctx.env) that key \
                     a reactive function's result, before the lookup.",
                )
                .with_unit("s")
                .with_boundaries(VIEWER_FACTS_BUCKETS.to_vec())
                .build(),
        }
    }
}

/// The cache's size gauges, reading what the cache publishes
/// ([`sources::set_read_plane_cache`]). Per process: sum across replicas.
pub(super) fn observables(meter: &Meter) -> Vec<ObservableHandle> {
    vec![
        ObservableHandle::U64(
            meter
                .u64_observable_gauge("oxy.custom_app.read_plane.entries")
                .with_description(
                    "Results this process's read-plane cache holds. Per process: sum across \
                     replicas.",
                )
                .with_unit("{entry}")
                .with_callback(|observer| {
                    observer.observe(sources::READ_PLANE_ENTRIES.load(Ordering::Relaxed), &[]);
                })
                .build(),
        ),
        ObservableHandle::U64(
            meter
                .u64_observable_gauge("oxy.custom_app.read_plane.bytes")
                .with_description(
                    "Result bytes this process's read-plane cache holds, against its byte \
                     budget. Per process: sum across replicas.",
                )
                .with_unit("By")
                .with_callback(|observer| {
                    observer.observe(sources::READ_PLANE_BYTES.load(Ordering::Relaxed), &[]);
                })
                .build(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use opentelemetry::metrics::MeterProvider as _;
    use opentelemetry_sdk::metrics::SdkMeterProvider;

    use super::*;
    use crate::metrics::SharedManualReader;
    use crate::metrics::exposition::render;

    /// Each instrument renders under the name and type a query will name;
    /// the read plane's queries are written against these.
    #[test]
    fn every_read_plane_instrument_renders_with_its_type() {
        let reader = SharedManualReader::new();
        let provider = SdkMeterProvider::builder()
            .with_reader(reader.clone())
            .build();
        let meter = provider.meter("oxy");
        let i = ReadPlaneInstruments::new(&meter);
        let _observables = observables(&meter);
        i.lookups.add(1, &[]);
        i.observe.add(1, &[]);
        i.uncacheable.add(1, &[]);
        i.invalidations.add(1, &[]);
        i.viewer_facts_duration.record(0.002, &[]);

        let body = render(&reader);
        let types: BTreeMap<&str, &str> = body
            .lines()
            .filter_map(|l| l.strip_prefix("# TYPE ")?.rsplit_once(' '))
            .collect();
        for (name, expected) in [
            ("oxy_custom_app_read_plane_lookups_total", "counter"),
            ("oxy_custom_app_read_plane_observe_total", "counter"),
            ("oxy_custom_app_read_plane_uncacheable_total", "counter"),
            ("oxy_custom_app_read_plane_invalidations_total", "counter"),
            (
                "oxy_custom_app_read_plane_viewer_facts_duration_seconds",
                "histogram",
            ),
            ("oxy_custom_app_read_plane_entries", "gauge"),
            ("oxy_custom_app_read_plane_bytes", "gauge"),
        ] {
            assert_eq!(types.get(name), Some(&expected), "{name}\n{body}");
        }
    }
}
