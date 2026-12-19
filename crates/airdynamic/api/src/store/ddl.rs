//! The Airhouse DDL for schema `oxy_airdynamic`: 14 keyless tables (design §10.2).
//!
//! DuckLake has no indexes, primary keys or unique constraints, and one table that declares
//! one leaves its writer inert, so none appears here (the `airhouse_ddl_declares_no_keys` guard
//! reads this file). Each table is long and narrow, and starts with the four columns every row
//! carries: `world`, `world_kind`, `run_id` and `written_at` (the run's write time, UTC
//! micros). Types follow one rule:
//! - an instant in UTC microseconds is `TIMESTAMPTZ`;
//! - a grain step is `t BIGINT`, beside `target_time TIMESTAMP`, its local period start;
//! - ids and hashes are 32-character hex `VARCHAR`;
//! - codes are their stored names (`sql::censor_name`, `CheckCode::as_str`, …);
//! - unsigned integers are signed columns one size up, or `BIGINT`.
//!
//! The statements only ever add: a table changes by a new nullable column, never a dropped or
//! retyped one, so an older binary still writes to a newer schema.

/// Every statement, in order: the schema, then each table.
pub const DDL: &[&str] = &[
    "CREATE SCHEMA IF NOT EXISTS oxy_airdynamic",
    PREDICTIONS,
    PREDICTION_QUANTILES,
    OBSERVATIONS,
    STATE_VALUES,
    DECISIONS,
    SCORES,
    SCORE_LEVELS,
    CHECKS,
    SUPPORT_BINS,
    RUN_COMMITS,
    DETECTOR_STATE,
    ALARMS,
    EVENTS,
    TRUST_FLAGS,
];

/// L2: one row per prediction version. `source` is the run's `PredictionSource` name.
const PREDICTIONS: &str = "CREATE TABLE IF NOT EXISTS oxy_airdynamic.predictions (\
    world VARCHAR, world_kind VARCHAR, run_id VARCHAR, written_at BIGINT, \
    source VARCHAR, prediction_id VARCHAR, series_key VARCHAR, target VARCHAR, \
    t BIGINT, target_time TIMESTAMP, issued_at TIMESTAMPTZ, recorded_at TIMESTAMPTZ, \
    horizon BIGINT, model_id VARCHAR, producer VARCHAR, model_version VARCHAR, \
    config_hash VARCHAR, point DOUBLE, epistemic_sd DOUBLE, prob DOUBLE, backfill BOOLEAN, \
    support_violation INTEGER)";

/// L2: a prediction's quantile function, one row per level.
const PREDICTION_QUANTILES: &str = "CREATE TABLE IF NOT EXISTS oxy_airdynamic.prediction_quantiles (\
    world VARCHAR, world_kind VARCHAR, run_id VARCHAR, written_at BIGINT, \
    prediction_id VARCHAR, level DOUBLE, value DOUBLE, recorded_at TIMESTAMPTZ)";

/// L1: an outcome interval; an infinite bound is `NULL`, read with its `censor_kind`.
const OBSERVATIONS: &str = "CREATE TABLE IF NOT EXISTS oxy_airdynamic.observations (\
    world VARCHAR, world_kind VARCHAR, run_id VARCHAR, written_at BIGINT, \
    revision_id VARCHAR, series_key VARCHAR, target VARCHAR, t BIGINT, \
    target_time TIMESTAMP, lo DOUBLE, hi DOUBLE, censor_kind VARCHAR, obs_version VARCHAR, \
    observed_at TIMESTAMPTZ)";

/// L1: a feature value as seen; `observed_at` is the run's write time.
const STATE_VALUES: &str = "CREATE TABLE IF NOT EXISTS oxy_airdynamic.state_values (\
    world VARCHAR, world_kind VARCHAR, run_id VARCHAR, written_at BIGINT, \
    series_key VARCHAR, t BIGINT, target_time TIMESTAMP, feature VARCHAR, value DOUBLE, \
    available_at TIMESTAMPTZ, observed_at TIMESTAMPTZ)";

/// L1: the decision log, every version kept.
const DECISIONS: &str = "CREATE TABLE IF NOT EXISTS oxy_airdynamic.decisions (\
    world VARCHAR, world_kind VARCHAR, run_id VARCHAR, written_at BIGINT, \
    series_key VARCHAR, t BIGINT, target_time TIMESTAMP, action VARCHAR, \
    recommended DOUBLE, taken DOUBLE, propensity DOUBLE, arm VARCHAR, \
    policy_version VARCHAR, recorded_at TIMESTAMPTZ, first_seen BOOLEAN, mutated BOOLEAN)";

/// L3: a scored prediction, stamped with the revision, build and kernel that scored it;
/// `scored_at` is the run's write time. A `closed` row is a retraction, its metrics `NULL`.
const SCORES: &str = "CREATE TABLE IF NOT EXISTS oxy_airdynamic.scores (\
    world VARCHAR, world_kind VARCHAR, run_id VARCHAR, written_at BIGINT, \
    revision_id VARCHAR, module_build_id VARCHAR, kernel_version VARCHAR, \
    scored_at TIMESTAMPTZ, prediction_id VARCHAR, obs_version VARCHAR, \
    obs_observed_at TIMESTAMPTZ, pred_recorded_at TIMESTAMPTZ, series_key VARCHAR, \
    group_key VARCHAR, target VARCHAR, model_id VARCHAR, producer VARCHAR, \
    model_version VARCHAR, config_hash VARCHAR, horizon BIGINT, issued_at TIMESTAMPTZ, \
    backfill BOOLEAN, settled BOOLEAN, t BIGINT, target_time TIMESTAMP, \
    censor_kind VARCHAR, support_violation INTEGER, has_dist BOOLEAN, \
    informative BOOLEAN, zero_mass BOOLEAN, residual DOUBLE, pit_z DOUBLE, \
    log_score DOUBLE, pit_u DOUBLE, point DOUBLE, value_weight DOUBLE, y_ref DOUBLE)";

/// L3: pinball and coverage per level; `cover_state` is set on coverage rows only.
const SCORE_LEVELS: &str = "CREATE TABLE IF NOT EXISTS oxy_airdynamic.score_levels (\
    world VARCHAR, world_kind VARCHAR, run_id VARCHAR, written_at BIGINT, \
    prediction_id VARCHAR, obs_observed_at TIMESTAMPTZ, metric VARCHAR, level DOUBLE, \
    value DOUBLE, cover_state VARCHAR, scored_at TIMESTAMPTZ)";

/// The per-series detail behind Postgres' check summaries.
const CHECKS: &str = "CREATE TABLE IF NOT EXISTS oxy_airdynamic.checks (\
    world VARCHAR, world_kind VARCHAR, run_id VARCHAR, written_at BIGINT, \
    check_code VARCHAR, target VARCHAR, producer VARCHAR, series_key VARCHAR, t BIGINT, \
    target_time TIMESTAMP, count BIGINT, value DOUBLE)";

/// L2: training support, one put per run. `row_kind` is `model` (the parameters), `feature`
/// (a feature's name and tail range, `code` its index), `bin` (a marginal bin, `bin` its
/// position), `pair` (an action and its condition, `code` = feature count + 1 + pair index),
/// `pair_summary` (the pair summary is present) or `pair_bin`; `write/support.rs` has the rest.
const SUPPORT_BINS: &str = "CREATE TABLE IF NOT EXISTS oxy_airdynamic.support_bins (\
    world VARCHAR, world_kind VARCHAR, run_id VARCHAR, written_at BIGINT, \
    producer VARCHAR, model_version VARCHAR, row_kind VARCHAR, code INTEGER, bin INTEGER, \
    feature VARCHAR, condition VARCHAR, bin_lo DOUBLE, bin_hi DOUBLE, count BIGINT, \
    range_lo DOUBLE, range_hi DOUBLE, seen_lo DOUBLE, seen_hi DOUBLE, bins INTEGER, \
    tail DOUBLE, n_min BIGINT, fitted_at TIMESTAMPTZ)";

/// The marker a run writes last: readers see only runs that have one.
const RUN_COMMITS: &str = "CREATE TABLE IF NOT EXISTS oxy_airdynamic.run_commits (\
    world VARCHAR, world_kind VARCHAR, run_id VARCHAR, written_at BIGINT, \
    kind VARCHAR, source VARCHAR, revision_id VARCHAR, module_build_id VARCHAR, \
    kernel_version VARCHAR, watermark BIGINT, committed_at TIMESTAMPTZ)";

/// L4: one field of a detector's snapshot at a watermark, for rewind and replay.
const DETECTOR_STATE: &str = "CREATE TABLE IF NOT EXISTS oxy_airdynamic.detector_state (\
    world VARCHAR, world_kind VARCHAR, run_id VARCHAR, written_at BIGINT, \
    detector VARCHAR, series_key VARCHAR, target VARCHAR, producer VARCHAR, \
    horizon BIGINT, mode VARCHAR, watermark BIGINT, field VARCHAR, value DOUBLE)";

/// L4: a detector hit opening or closing an alarm.
const ALARMS: &str = "CREATE TABLE IF NOT EXISTS oxy_airdynamic.alarms (\
    world VARCHAR, world_kind VARCHAR, run_id VARCHAR, written_at BIGINT, \
    alarm_id VARCHAR, detector VARCHAR, series_key VARCHAR, target VARCHAR, \
    producer VARCHAR, horizon BIGINT, mode VARCHAR, dir VARCHAR, hit_kind VARCHAR, \
    t BIGINT, target_time TIMESTAMP, stat DOUBLE)";

/// L5: a breach, its threshold, verdict and lost value.
const EVENTS: &str = "CREATE TABLE IF NOT EXISTS oxy_airdynamic.events (\
    world VARCHAR, world_kind VARCHAR, run_id VARCHAR, written_at BIGINT, \
    event VARCHAR, series_key VARCHAR, t BIGINT, target_time TIMESTAMP, threshold DOUBLE, \
    verdict VARCHAR, lost_lo DOUBLE, lost_hi DOUBLE)";

/// L5: a trust state per (series, target, producer).
const TRUST_FLAGS: &str = "CREATE TABLE IF NOT EXISTS oxy_airdynamic.trust_flags (\
    world VARCHAR, world_kind VARCHAR, run_id VARCHAR, written_at BIGINT, \
    series_key VARCHAR, target VARCHAR, producer VARCHAR, level VARCHAR, reason VARCHAR)";
