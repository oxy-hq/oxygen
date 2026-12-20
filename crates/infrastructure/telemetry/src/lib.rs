//! Platform telemetry — what an **operator** of Oxy sees in ClickStack /
//! HyperDX: every `tracing` span and event this process emits, shipped over
//! OTLP to the cluster's OpenTelemetry collector, plus the structured log
//! format the container runtime captures from stderr.
//!
//! Not to be confused with `oxy-observability`, the **product** feature: that
//! crate's `SpanCollectorLayer` writes agent / automation spans into the
//! tenant-facing ClickHouse (`OXY_CLICKHOUSE_*`) that the in-app Traces console
//! reads. The two are different stores answering different questions, and they
//! are wired independently — a deployment can run either, both, or neither.
//!
//! One `tracing` subscriber, several sinks. `oxy-server`'s `logging` module
//! composes them; this crate owns the pieces:
//!
//! | Module          | What it provides                                                      |
//! |-----------------|-----------------------------------------------------------------------|
//! | [`otel`]        | The OTLP trace + log exporters as subscriber layers, and their shutdown |
//! | [`metrics`]     | The third signal: one instrument set behind a Prometheus reader and an opt-in OTLP one |
//! | [`resource`]    | Who is emitting: `service.name` per fleet role, version, environment  |
//! | [`json_format`] | The stderr JSON line: flat fields, `trace_id` / `span_id`, current span |
//! | [`http_trace`]  | One `SERVER` span per HTTP request, named by route, W3C parent honoured |
//! | [`http_metrics`] | RED metrics per request, sharing `http_trace`'s route source |
//! | [`propagation`] | `traceparent` injection for the internal serve → ide hop               |
//! | [`stderr_capture`] | Every stray stderr line (dependencies, C libs, panics) as JSON, repeats collapsed |
//! | [`sentry_config`] | The Sentry client: its options, `init_sentry`, and the `before_send` / `before_send_log` that apply [`sentry_filter`] |
//! | [`sentry_filter`] | What reaches Sentry: `error` an event, `warn` a breadcrumb, custom-app targets and surfaces nothing |
//! | [`sentry_layer`] | The Sentry `tracing` layer: per-surface layers behind one `sentry_disposition` call, spans refused |
//! | [`sentry_surface`] | The custom-app surface tag on a request's hub, and the stream that carries a hub across polls |
//!
//! ## Configuration is the OpenTelemetry environment contract
//!
//! The context layer (ids on every span and log line, `traceparent` on the
//! internal hop) is on for every server-shaped process; `OTEL_SDK_DISABLED`
//! turns it off. Nothing *leaves* until `OTEL_EXPORTER_OTLP_ENDPOINT` (or a
//! per-signal `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT` / `_LOGS_ENDPOINT`) is set —
//! the SDK's own `localhost:4318` default is deliberately *not* honoured, or a
//! laptop without a collector would log an export failure every five seconds.
//! From there the standard variables apply: `OTEL_SERVICE_NAME`,
//! `OTEL_RESOURCE_ATTRIBUTES`, `OTEL_EXPORTER_OTLP_HEADERS` (HyperDX Cloud's
//! `authorization`), `OTEL_TRACES_SAMPLER` / `_ARG`, `OTEL_BSP_*`,
//! `OTEL_SDK_DISABLED`, `OTEL_TRACES_EXPORTER` (`none` switches traces off) and
//! `OTEL_LOGS_EXPORTER` (`otlp` switches logs *on* — opt-in, see `otel`). The
//! one Oxy-specific knob is
//! `OXY_OTEL_FILTER`, a `RUST_LOG`-style directive string that decides what is
//! *exported*, independent of what is *printed* (`OXY_LOG_LEVEL`).
//!
//! The full operator guide is `internal-docs/platform-telemetry.md`.

pub mod fresh_verdict;
pub mod http_metrics;
pub mod http_trace;
pub mod image_tag;
pub mod json_format;
pub mod metrics;
pub mod otel;
pub mod propagation;
pub mod resource;
pub mod sentry_config;
pub mod sentry_filter;
// The per-surface Sentry layers behind `sentry_filter::sentry_tracing_layer`,
// kept out of the over-budget `sentry_filter.rs`.
pub mod sentry_layer;
// Pins that the per-surface layers reach what the legacy `EventFilter` did,
// kept out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_exempt_exist_tests;
#[cfg(test)]
mod sentry_filter_layers_pins_tests;
#[cfg(test)]
mod sentry_filter_move_pins_tests;
#[cfg(test)]
mod sentry_filter_w3_pins_tests;
pub mod sentry_surface;
pub mod stderr_capture;
pub mod with_dispatch;

// Sentry pins for decompose W2's moves, kept out of the over-budget
// `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_w2_pins_tests;

// Sentry pins for decompose W4's moves (the project context and what is
// keyed on it), kept out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_w4_pins_tests;

// Sentry pins for decompose W5's moves (the preview platform and its run
// resolver), kept out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_w5_pins_tests;

// Sentry pins for decompose W6a's moves (the custom-app gate's response half
// and the semantic boundary), kept out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_w6a_pins_tests;

// Sentry pins for decompose W7's moves (the workspace middleware, the
// Factory-access gate, the preview read-only adapter), kept out of the
// over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_w7_pins_tests;

// Sentry pins for decompose W6b's moves (the queued analytics run and the
// driver's context builders), kept out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_w6b_pins_tests;

// Sentry pins for depth E6 4/5's moves (the chat run's and memory merge's
// executors up into `oxy-api-threads`, the function seam's impl into
// `oxy-api-custom-apps`), kept out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_e6_pins_tests;

// Sentry pins for domain CA3's moves (the custom-app data plane and agent
// surface out of `oxy-api-custom-apps` into `oxy-api-custom-apps-agent`), kept
// out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_ca3_pins_tests;

// And its second cut's (the promote checks into
// `oxy-api-custom-apps-build-checks`, their producer into `oxy-custom-apps`).
#[cfg(test)]
mod sentry_filter_ca3_build_checks_pins_tests;

// And custom-apps split C10b's (the publish saga into
// `oxy-api-custom-apps-publish`).
#[cfg(test)]
mod sentry_filter_c10b_publish_pins_tests;

// Sentry pins for domain S2-c's move (the request link bases out of
// `oxy_surface_core::session` into `oxy_host_dispatch::link_base`), kept out of the
// over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_s2c_pins_tests;

// Sentry pins for depth E10's moves (the write hold, the statement classifier
// and the rollup short-circuit out of `oxy-surface-core` into
// `oxy-workspace-runtime`), kept out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_e10_pins_tests;

// Sentry pins for depth wave G's moves out of `oxy` (servability, the secret
// store, the GitHub client and token, the working-copy path, the config model
// and the compile-time semantic gate), kept out of the over-budget
// `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_g_pins_tests;

// Sentry pins for depth F2's move (the customer-run predicate out of
// `oxy-usage-report` into `agentic-runtime`), kept out of the over-budget
// `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_f2_pins_tests;

// Sentry pins for domain S2-e's moves (the task router's listener settings
// out of `oxy-surface-core`, chat's listener seam out of `oxy-api-threads`, both
// into `oxy-server`), kept out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_s2e_pins_tests;

// Sentry pins for domain R1's move (the agentic runtime vocabulary out of
// `agentic-runtime` into `agentic-core`), kept out of the over-budget
// `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_r1_pins_tests;

// Sentry pins for domain R5's move (`agentic-ports` dissolved into
// `agentic-runtime`, `agentic-core` and `agentic-llm`; the semantic contract
// into `oxy-airlayer-compat`), kept out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_r5_pins_tests;

// Domain R5's guard: the contracts that left a data-plane prefix log nothing.
#[cfg(test)]
mod sentry_filter_r5_no_log_guard_tests;
// V3-b: the semantic compile, folded into `oxy_airlayer_compat::query`, stays
// the data plane. Kept out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_v3b_pins_tests;
// S7-4b: the local DuckDB pool, out of `oxy::connector` into
// `agentic_connector::local_duckdb_pool`, stays the data plane.
#[cfg(test)]
mod sentry_filter_s7_4b_pins_tests;
// Domain S3-7 P-1: the preview connector, into `agentic_connector`, where its
// Sentry Logs are shaped.
#[cfg(test)]
mod sentry_filter_s3_p1_pins_tests;
// Domain S3-7 CA-b: the write hold, the statement classifier and the JSON row
// sinks, into `agentic_connector`, where their Sentry Logs are shaped.
#[cfg(test)]
mod sentry_filter_s3_cab_pins_tests;
// Domain S3-7 CA-c: the custom-app function seams, up to `oxy-server` under
// the same `custom_apps` marker, so still dropped.
#[cfg(test)]
mod sentry_filter_s3_cac_pins_tests;
// Domain S3-7 CA-d2: the custom-app data plane's port adapter, in `oxy-server`
// under the same `custom_apps` marker, so dropped.
#[cfg(test)]
mod sentry_filter_s3_cad_pins_tests;

// Sentry pins for depth agentic-4 A1's move (the platform handle out of
// `agentic_pipeline::platform` into `agentic_ports::platform`, since dissolved
// into `agentic_runtime::platform` by domain R5), kept out of the over-budget
// `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_agentic4_pins_tests;

// Sentry pins for depth agentic-4 P2's move (`airhouse::connector` into
// `agentic_connector::airhouse`): the data plane at both paths.
#[cfg(test)]
mod sentry_filter_agentic4_p2_pins_tests;

// Sentry pins for decompose R0's move (the router seams into `oxy-surface-core`),
// kept out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_r0_pins_tests;

// Sentry pins for decompose BL-W's move (`oxy serve`'s boot jobs out of
// `oxy-app`'s `api_router`), kept out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_blw_pins_tests;

// Sentry pins for decompose BL1's move (the background drivers up into
// `oxy-server`'s `drivers`), kept out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_bl1_pins_tests;

// Sentry pins for decompose LT (`oxy-server`'s modules log as `oxy_server::`,
// not the binary's `oxy::`), kept out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_lt_pins_tests;

// Sentry pins for decompose LIFT (the router assembly up from `oxy-app` into
// `oxy-server`), kept out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_lift_pins_tests;

// Sentry pins for decompose SD (the demo seed up from `oxy-app`'s CLI into
// `oxy-server`'s `dev::seed`), kept out of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_sd_pins_tests;

// Sentry pins for decompose CLI (the one-shot commands and the managed
// connection resolver up from `oxy-app` into `oxy-server`), kept out of the
// over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_cli_pins_tests;

// Sentry pins for domain G-root-a (the global driver's loops and the seeds out
// of `oxy-server` into `oxy-commands`), kept out of the over-budget
// `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_groot_a_pins_tests;

/// Framework crates whose `info`/`debug` output is wire-level chatter, not
/// something an operator acts on: HTTP frames, raw SQL, TLS handshakes. Both
/// the stderr layers and the OTLP layers append this to whatever level the
/// operator asked for, so raising `OXY_LOG_LEVEL=debug` stays readable.
/// The framework half is `oxy_shared::log_noise::FRAMEWORK_NOISE_DIRECTIVES`
/// (prefix semantics and the measurements behind each entry are documented
/// there); this constant is that list plus the one platform-only entry below.
/// `RUST_LOG` / `OXY_OTEL_FILTER` bypass it entirely — the expert escape hatch.
///
/// `custom_app_function` is not framework chatter but a privacy boundary: it
/// is the target of a tenant's `ctx.log()` lines from an Oxy Function, whose
/// content routinely carries application data. The platform store (stderr,
/// OTLP) gets an app's `warn`/`error` lines with their trace id and nothing
/// below; the product store keeps every line behind the app-admin gate
/// through its own filter, which this list does not touch.
pub const NOISY_CRATE_DIRECTIVES: &str = concat!(
    oxy_shared::framework_noise_directives!(),
    ",custom_app_function=warn"
);

/// The framework half alone — what every filter shares, the product
/// observability store included. Lives in `oxy-shared` so that store's crate
/// does not take the OTLP SDK for one string.
pub use oxy_shared::log_noise::FRAMEWORK_NOISE_DIRECTIVES;

/// `"{level},{NOISY_CRATE_DIRECTIVES}"` — the directive string both the stderr
/// and the export filters are built from when the operator gives only a level.
///
/// At `debug` and `trace` it also lets `sqlx::query` through: that target is
/// the statement log, and `sqlx=warn` in the noise list would otherwise hold it
/// — so raising the level *because* the database is the suspect showed nothing
/// from the database. Below `debug` nothing changes; `oxy-platform` only turns
/// sea-orm's statement logging on at that level too.
pub fn directives_for_level(level: &str) -> String {
    let base = format!("{level},{NOISY_CRATE_DIRECTIVES}");
    match level.trim() {
        "debug" | "trace" => format!("{base},sqlx::query={level}"),
        _ => base,
    }
}

/// THE constructor for a non-Sentry sink's filter (stderr, the log file, JSON,
/// OTLP traces and logs): `EnvFilter::new(directives)` with the `OxyError`
/// Sentry report switched off ([`without_sentry_report`]). Build a sink's
/// filter here rather than with `EnvFilter::new`; `oxy-guards`'
/// `sink_filters_keep_the_sentry_report_out` fails on a sink built any other
/// way.
///
/// The filter is asked again for every event and span
/// ([`fresh_verdict::FreshVerdict`]): without that, a `warn!` or `error!`
/// logged straight after a database statement reached no sink at all.
pub fn sink_filter(directives: &str) -> fresh_verdict::FreshVerdict<tracing_subscriber::EnvFilter> {
    fresh_verdict::FreshVerdict::new(without_sentry_report(tracing_subscriber::EnvFilter::new(
        directives,
    )))
}

/// `filter`, with the `OxyError` Sentry report
/// (`oxy_shared::errors::SENTRY_REPORT_TARGET`) switched off. Every non-Sentry
/// sink's filter goes through this: that event carries what only a Sentry
/// issue's extras ever held (a tool call's `param`), and the sink already has
/// the `Error occurred` line. Added last, so a `RUST_LOG` cannot let it back in.
/// For a filter built from a directive string, use [`sink_filter`].
pub fn without_sentry_report(
    filter: tracing_subscriber::EnvFilter,
) -> tracing_subscriber::EnvFilter {
    filter.add_directive(
        oxy_shared::errors::SENTRY_REPORT_OFF
            .parse()
            .expect("SENTRY_REPORT_OFF is a valid directive"),
    )
}

#[cfg(test)]
mod sentry_filter_previews_pins_tests;

// Sentry pins for crate-tiers stage D1's move of the Airhouse tenant client
// (`oxy_cameras::airhouse` → `airhouse::tenant`).
#[cfg(test)]
mod sentry_filter_tenant_client_pins_tests;

// Sentry pins for crate-depth B2's moves into `oxy-api-data-plane`, kept out
// of the over-budget `sentry_filter.rs`.
#[cfg(test)]
mod sentry_filter_data_plane_surface_pins_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::EnvFilter;

    /// Parsing proves the string is well-formed; this proves the *prefix*
    /// semantics the list relies on — a segment-vs-prefix mistake would pass
    /// the parse test and suppress nothing.
    #[test]
    fn the_noisy_list_suppresses_by_prefix_and_leaves_oxy_alone() {
        use std::sync::{Arc, Mutex};
        use tracing_subscriber::Layer;
        use tracing_subscriber::layer::SubscriberExt;

        #[derive(Clone, Default)]
        struct Seen(Arc<Mutex<Vec<String>>>);
        impl<S: tracing::Subscriber> Layer<S> for Seen {
            fn on_event(
                &self,
                event: &tracing::Event<'_>,
                _ctx: tracing_subscriber::layer::Context<'_, S>,
            ) {
                self.0.lock().unwrap().push(format!(
                    "{}:{}",
                    event.metadata().target(),
                    event.metadata().level()
                ));
            }
        }
        let seen = Seen::default();
        let filter = EnvFilter::new(directives_for_level("debug"));
        let subscriber = tracing_subscriber::registry().with(seen.clone().with_filter(filter));
        let _guard = tracing::subscriber::set_default(subscriber);

        tracing::debug!(target: "opentelemetry_sdk", "BatchSpanProcessor.ExportingDueToTimer");
        tracing::debug!(target: "opentelemetry-otlp", "HttpClient.ExportStarted");
        tracing::debug!(target: "aws_smithy_runtime_api::client::interceptors", "x");
        tracing::debug!(target: "aws_sdk_s3::operation", "x");
        tracing::debug!(target: "hyper_rustls::config", "x");
        tracing::debug!(target: "tower_http::trace", "x");
        tracing::debug!(target: "tower::buffer::worker", "x");
        tracing::debug!(target: "clickhouse::insert", "x");
        tracing::info!(target: "custom_app_function", "a tenant's ctx.log() line");
        tracing::warn!(target: "opentelemetry_sdk", "BatchSpanProcessor.SpanDropped");
        tracing::debug!(target: "oxy_app::server::api", "kept");
        tracing::debug!(target: "agentic_llm::genai", "kept");

        let seen = seen.0.lock().unwrap().clone();
        assert_eq!(
            seen,
            vec![
                "opentelemetry_sdk:WARN".to_string(),
                "oxy_app::server::api:DEBUG".to_string(),
                "agentic_llm::genai:DEBUG".to_string(),
            ],
            "framework debug (tower family included) and a tenant's ctx.log() info are \
             suppressed on the platform side; warns and oxy's own debug pass"
        );
    }

    /// sqlx logs each statement under `sqlx::query` — at `info` from sea-orm's
    /// `sqlx_logging(true)`, at `debug` by sqlx's own default on the IAM pool.
    /// `sqlx=warn` held both, so raising the level to look at the database
    /// showed nothing from it. They must pass at `debug` and stay quiet below.
    #[test]
    fn statements_pass_only_when_the_level_was_raised_to_debug() {
        use std::sync::{Arc, Mutex};
        use tracing_subscriber::Layer;
        use tracing_subscriber::layer::SubscriberExt;

        #[derive(Clone, Default)]
        struct Seen(Arc<Mutex<Vec<String>>>);
        impl<S: tracing::Subscriber> Layer<S> for Seen {
            fn on_event(
                &self,
                event: &tracing::Event<'_>,
                _ctx: tracing_subscriber::layer::Context<'_, S>,
            ) {
                self.0.lock().unwrap().push(format!(
                    "{}:{}",
                    event.metadata().target(),
                    event.metadata().level()
                ));
            }
        }
        let seen_at = |level: &str| {
            let seen = Seen::default();
            let filter = EnvFilter::new(directives_for_level(level));
            let subscriber = tracing_subscriber::registry().with(seen.clone().with_filter(filter));
            let _guard = tracing::subscriber::set_default(subscriber);
            tracing::info!(target: "sqlx::query", "sea-orm statement");
            tracing::debug!(target: "sqlx::query", "sqlx default statement");
            tracing::debug!(target: "sqlx::postgres::notice", "the rest of sqlx");
            let seen = seen.0.lock().unwrap().clone();
            seen
        };

        for level in ["debug", "trace"] {
            assert_eq!(
                seen_at(level),
                vec![
                    "sqlx::query:INFO".to_string(),
                    "sqlx::query:DEBUG".to_string()
                ],
                "{level}: statements pass, the rest of sqlx stays at warn"
            );
        }
        for level in ["warn", "info"] {
            assert!(seen_at(level).is_empty(), "{level} must not log statements");
        }
    }

    #[test]
    fn the_noisy_list_parses_as_env_filter_directives() {
        // A typo here would make EnvFilter::new panic at boot, in every mode.
        for level in ["warn", "info", "debug", "trace"] {
            let directives = directives_for_level(level);
            EnvFilter::try_new(&directives)
                .unwrap_or_else(|e| panic!("{directives:?} did not parse: {e}"));
        }
    }
}
#[cfg(test)]
mod sentry_filter_s1_6b_pins_tests;
#[cfg(test)]
mod sentry_filter_s1_6c_pins_tests;
#[cfg(test)]
mod sentry_filter_s2_f3_pins_tests;
