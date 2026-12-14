//! The inbound HTTP instruments: the request histogram and in-flight gauge
//! every request records, and the two the admission layer records (what it
//! shed, and the event streams it is holding open).
//!
//! Beside [`super::instruments`] rather than in it, like the read plane's
//! ([`super::read_plane_instruments`]), so the set reads as one. The first two
//! keep the OpenTelemetry semantic-convention names verbatim; the admission
//! pair describes Oxy's own mechanism and is `oxy.*`
//! (`internal-docs/platform-metrics.md`).

use opentelemetry::metrics::{Counter, Histogram, Meter, UpDownCounter};

use super::instruments::HTTP_DURATION_BUCKETS;

/// The inbound HTTP instruments.
pub struct HttpInstruments {
    /// `http.server.request.duration` — the RED triad for every inbound
    /// request. Rate and errors are both derivable from this one histogram
    /// (`_count` and a `http.response.status_code` filter), so there is no
    /// separate request counter.
    pub request_duration: Histogram<f64>,
    /// `http.server.active_requests` — in-flight requests. The saturation
    /// signal a duration histogram cannot give: a queue builds here before it
    /// shows up as latency.
    pub active_requests: UpDownCounter<i64>,
    /// `oxy.http.admission.shed` — requests the admission layer refused with
    /// `503 + Retry-After`, by `oxy.reason`: which ceiling bound
    /// (`record::HTTP_ADMISSION_SHED_REASONS`, a closed set). No workspace
    /// label: the id comes from the URL before anything has authenticated it.
    pub admission_shed: Counter<u64>,
    /// `oxy.http.open_streams` — event streams (`text/event-stream`) this
    /// process is holding open.
    ///
    /// `http.server.active_requests` cannot say this: it counts a request
    /// until its response head exists, and a stream's head is written in
    /// milliseconds while its body lives for hours. This is the number the
    /// stream ceiling (`OXY_MAX_INFLIGHT_STREAMS`) is compared against.
    pub open_streams: UpDownCounter<i64>,
}

impl HttpInstruments {
    pub(super) fn new(meter: &Meter) -> Self {
        Self {
            request_duration: meter
                .f64_histogram("http.server.request.duration")
                .with_description("Duration of inbound HTTP server requests.")
                .with_unit("s")
                .with_boundaries(HTTP_DURATION_BUCKETS.to_vec())
                .build(),
            active_requests: meter
                .i64_up_down_counter("http.server.active_requests")
                .with_description("Inbound HTTP requests currently being served.")
                .with_unit("{request}")
                .build(),
            admission_shed: meter
                .u64_counter("oxy.http.admission.shed")
                .with_description(
                    "Requests the admission layer refused with 503 and Retry-After, by which \
                     ceiling bound: the replica's or one workspace's share, for requests or for \
                     open event streams.",
                )
                .with_unit("{request}")
                .build(),
            open_streams: meter
                .i64_up_down_counter("oxy.http.open_streams")
                .with_description(
                    "Event streams (text/event-stream) this process is holding open, counted \
                     until the stream ends rather than until its response head is written.",
                )
                .with_unit("{stream}")
                .build(),
        }
    }
}
