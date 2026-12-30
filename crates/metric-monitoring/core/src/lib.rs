//! Time-series anomaly detection over the semantic-model metric tree.
//!
//! Three pieces:
//! - [`airdynamic_record`] — a monitor with `record_forecasts: true` as an
//!   Airdynamic producer: each scan's scored points become queued
//!   `airdynamic_record` commands.
//! - [`backfill`] — a recording monitor's forecast history: the monitor refit
//!   at past origins, each origin's forward rows queued as `airdynamic_record`
//!   commands by one `metric_monitor_backfill` task.
//! - [`config`] — `.monitor.yml` parser; per-workspace list of monitored
//!   (measure, time-dim, granularity) tuples.
//! - [`detect`] — MSTL + AutoETS detector that flags anomalies in a tail
//!   window of a single time-series.
//! - [`forecast`] — the same model pointed forward: project a series past its
//!   last bucket, for the metric-tree scenario canvas. Shares [`gates`] with
//!   the detector so a projected expectation and a flagged one cannot
//!   disagree about what normal was.
//! - [`gates`] — statistical trust checks around the detector: how much
//!   history a series needs before it is scored at all, and which flags to
//!   suppress because the fit that produced them is not credible.
//! - [`metric_tree_baseline`], [`metric_tree_groups`], [`metric_tree_inputs`]
//!   — the scenario canvas's baseline read over the semantic-model metric
//!   tree: the shared query budget and the split-retry executor, per-view
//!   grouped values and the cross-view grouped fit, and the inputs a reached
//!   composite reads. Pure over airlayer; the HTTP handlers that call them
//!   (and build the executor from Oxy's connector pool) live in `oxy-app`,
//!   which re-exports these modules at their old `server::api::` paths.
//! - [`metric_tree_scenario`], [`metric_tree_projection`], [`metric_tree_series`]
//!   — the rest of the canvas's domain half: the routes' request and response
//!   shapes, the baseline reads and their notes, the unvalued diff; the
//!   projection's validation, seasonality resolution, per-view read and fit;
//!   and the bucketed time-series request with its timezone pad/trim. The
//!   handlers that call them are `oxy-api-metric-monitoring`'s, which
//!   re-exports the items at `metric_tree{,_projection}`.
//!   `metric_tree_series` is pure airlayer query shaping and lives in
//!   `oxy-airlayer-compat` since depth E9a; it is re-exported here.
//! - [`notify`] — the `notify:` block: which events a scan should announce,
//!   the once-per-event claim on them, and the Slack message. Posting it is
//!   the host's.
//! - [`preview`] — a dry run of one monitor: what the next scan would flag,
//!   with nothing written.
//! - [`service`] — orchestrator that loads the config, fetches each
//!   series via a [`MetricTreeRunner`], runs the detector, and returns
//!   a flat list of [`detect::DetectedAnomaly`] paired with the monitor
//!   that produced them. Persistence lives in the host (`oxy-app`), so the
//!   service doesn't take a database handle.
//!
//! [`MetricTreeRunner`]: oxy_airlayer_compat::MetricTreeRunner

pub mod airdynamic_record;
pub mod backfill;
pub mod config;
pub mod detect;
pub use oxy_forecast::{forecast, gates};
pub mod metric_tree_baseline;
pub mod metric_tree_groups;
pub mod metric_tree_inputs;
pub mod metric_tree_projection;
pub mod metric_tree_projection_run;
pub mod metric_tree_scenario;
/// The bucketed time-series request, owned by `oxy-airlayer-compat` since depth
/// E9a. Re-exported at its old path.
pub use oxy_airlayer_compat::metric_tree_series;
pub mod monitoring;
pub mod notify;
pub mod persist;
pub mod preview;
pub mod retention;
mod scan_summary;
mod scored;
pub mod service;
pub mod store;
pub mod tick;
mod tool_series;

// The scenario fit end to end against `example_new`'s committed CSVs through
// DuckDB, from `oxy-app`'s `tests/platform/` (decompose T-small, 2026-11-24).
#[cfg(test)]
mod metric_tree_fit_panel_tests;

#[cfg(test)]
mod scored_points_tests;

pub use config::{
    Direction, Granularity, LoadError as ConfigLoadError, MonitorConfig, MonitorEntry,
    MonitorScheduleConfig, Sensitivity, WeekStart, default_config_path, from_definition,
    load_from_file,
};
pub use detect::{
    Continuation, DetectError, DetectInputs, DetectedAnomaly, Detection, INTERVAL_LEVEL,
    Observation, ScoredPoint, Severity, detect, detect_anomalies, forecast_ahead,
};
pub use monitoring::OxyMonitoring;
pub use notify::NotifyConfig;
pub use oxy_forecast::{
    DEFAULT_INTERVAL_LEVEL, ProjectError, ProjectInputs, ProjectedBucket, ProjectionFit,
    fit_projection, min_history_buckets, project,
};
pub use persist::{load_open_events, persist_scan, upsert_anomalies, upsert_coverage};
pub use service::{
    Coverage, MonitorOutcome, OpenEvents, ScanError, ScanResult, ScanScope, SegmentKey,
    SegmentScan, scan_workspace,
};
pub use tick::{LastScanRegistry, TickError, TickOutcome, global_registry, tick_workspace};
