//! The workspace's Airhouse: every org fact a run reads or writes (design §10.2).

use super::PortError;
use crate::batch::{
    DecisionBatch, FeatureId, ObservationBatch, PredictionBatch, RunStamp, SeriesKey, StateBatch,
    TargetId,
};
use crate::grain::Grain;
use crate::rows::RunRows;
use crate::support::{PairSummary, SupportParams, SupportSummary};
use oxy_airdynamic_wire::codes::{PredictionSource, WorldKind};
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

/// A run's window, in grain steps: `t ∈ [from, to]`, settled through `settled_through`. An
/// inverted window (`to < from`) is empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub from: i64,
    pub to: i64,
    pub settled_through: i64,
}

/// What [`AirhouseStore::committed`] reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadScope {
    pub workspace_id: Uuid,
    pub world: Arc<str>,
    pub world_kind: WorldKind,
    pub window: Window,
    /// The first step of observations and scores read, at or before `window.from`: the run
    /// sets it to `from − season` when a stage has a season, else `from`.
    pub obs_from: i64,
    /// UTC micros: warehouse producers' predictions issued in this range are read whatever
    /// their `t`, with the state they were issued against.
    pub warehouse_issued_from_us: i64,
    pub warehouse_issued_to_us: i64,
    /// The world's `first_seen: true` targets, sorted: their observations are also read at the
    /// first settled version (see [`AirhouseStore`]).
    pub first_seen: Vec<TargetId>,
}

/// One producer model's training support, as the support task wrote it.
#[derive(Debug, Clone, PartialEq)]
pub struct SupportBins {
    pub producer: Arc<str>,
    pub model_version: Arc<str>,
    pub features: Vec<FeatureId>,
    /// The parameters the bins were fitted with, from the world's `detectors.support`.
    pub params: SupportParams,
    pub summary: SupportSummary,
    /// (action, condition) in the stage's declared order: pair `j` is persisted as code
    /// `F + 1 + j`.
    pub pairs: Vec<(FeatureId, FeatureId)>,
    pub pair_summary: Option<PairSummary>,
}

/// The committed state a run starts from: the step-3 read (design §11.2), field by field as
/// [`AirhouseStore`] states.
#[derive(Debug, Clone, Default)]
pub struct Prior {
    /// Exactly one row per key: its newest version.
    pub observations: ObservationBatch,
    /// Exactly one row per key of a `first_seen` target that has a settled version: its
    /// earliest settled version, which may be the same row as the newest. Its own field, so no
    /// reader infers a row's role from list order.
    pub first_settled: ObservationBatch,
    /// Per series with a committed observation, its first `t`, as the engine compares it with
    /// the window's `from` (a series is new when it is `>= from`): exact when at or after
    /// `from`; any `t` before `from` when the series has one there, so an adapter may stop its
    /// scan at the first such row. A series never observed is absent.
    pub entity_first_t: BTreeMap<(TargetId, SeriesKey), i64>,
    pub decisions: DecisionBatch,
    /// One batch per level grid.
    pub predictions: Vec<PredictionBatch>,
    /// Per prediction id, the observation and prediction versions its winning score was
    /// computed against.
    pub scored: BTreeMap<[u8; 16], ScoredVersion>,
    pub state: StateBatch,
    pub support: Vec<SupportBins>,
}

/// What a prediction's winning score was computed against: the observation version and the
/// prediction version (its `recorded_at`; a reference's is its `issued_at`, since a reference
/// has one version). A score is stale when either differs from the current one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScoredVersion {
    pub obs_version: [u8; 16],
    pub pred_recorded_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunKind {
    /// An `airdynamic_score` task run.
    Score,
    /// One host-op or HTTP ingest call.
    Ingest,
}

/// The run every written row is tagged with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRef {
    pub run_id: Arc<str>,
    pub kind: RunKind,
    pub workspace_id: Uuid,
    pub world: Arc<str>,
    pub stamp: RunStamp,
    /// Written to `predictions.source`: one source per run, and a score run's pull is
    /// `Warehouse`.
    pub source: PredictionSource,
    /// UTC micros, fixed once when the run starts writing: every row the run appends carries it
    /// as its write time (see [`AirhouseStore`]).
    /// - A score run takes it from [`super::control::score_written_at`]: strictly increasing
    ///   per world and recorded before the first append, so a retraction or a dependency
    ///   re-score wins its `scored_at` tie.
    /// - An ingest run carries its call's `Clock` reading, which no ledger orders: two ingest
    ///   runs, or an ingest and a score run, may share one value. Ingest runs write no scores.
    ///   One residual: two changed re-sends of a prediction in one microsecond carry one
    ///   `recorded_at`, so they tie and `run_id` (no order) picks the newest version; scoring
    ///   keys staleness on `recorded_at`, so that version may stay unscored until its
    ///   observation changes.
    pub written_at_us: i64,
    /// The world's one grain, which the store writes each row's `target_time` (the local
    /// period start of its `t`) from. `None` writes `target_time` `NULL`: a world whose stages
    /// do not share one step and zone (no score run reads one, [`crate::run::world_grain`]).
    pub grain: Option<Grain>,
}

/// The `run_commits` marker's payload.
///
/// `watermark` is the value the run meant to advance to. The ledger's watermark is the
/// authority: a run that commits and then gets `LeaseLost` at `advance` leaves a marker whose
/// `watermark` was never applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitInfo {
    pub watermark: Option<i64>,
    pub committed_at_us: i64,
}

/// `state_values` as of given instants: `series[i]` as of `as_of_us[i]` (equal lengths).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateQuery {
    pub workspace_id: Uuid,
    pub world: Arc<str>,
    pub world_kind: WorldKind,
    pub series: Vec<SeriesKey>,
    pub features: Vec<FeatureId>,
    pub as_of_us: Vec<i64>,
}

/// A `decisions` logical key (design §10.2): the series, the decision's `t` and the action.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DecisionKey {
    pub series: SeriesKey,
    pub t: i64,
    pub action: FeatureId,
}

/// The storage contract its adapter (`LiveAirhouseStore` in `oxy-api-airdynamic`) must meet (design §10.2).
///
/// **Where.** All of it sits in the workspace's Airhouse, schema `oxy_airdynamic`; none of it
/// ever goes to Oxy's Postgres. Tables are keyless, long and narrow, and every row carries
/// `world_kind` and `run_id`.
///
/// **Visibility.** Readers see only runs with a `run_commits` marker; rows a run appended
/// without committing are invisible to every method here. Reads are single statements, with
/// no `SET` or temp tables, and a paged read ends its `ORDER BY` in the logical key.
///
/// **Dedupe.** Every reader dedupes newest-wins per §10.2's logical keys:
/// - `scores` and `score_levels` order by `obs_observed_at DESC, scored_at DESC, run_id DESC`,
///   so a stalled run that scored an older observation late never wins;
/// - observations order by `observed_at`, predictions by `recorded_at` and state by
///   `written_at`;
/// - `decisions` are read as every version, oldest first by `recorded_at`, and the engine
///   picks first-seen;
/// - every one of these breaks a tie on the run's `written_at` (the stamp, strictly
///   increasing per world), and only then on `run_id`: two runs can read one clock value, and
///   a run id carries no order.
///
/// **Write-time columns are the engine's.** One value per run, [`RunRef::written_at_us`], is
/// written as `scores.scored_at`, `score_levels.scored_at`, `state_values.observed_at` and
/// every row's `written_at`. It is strictly increasing per world for score runs
/// ([`super::control::score_written_at`]); an ingest run carries its call's clock reading.
/// Scores and score levels share it, so their `scored_at` tie-break agrees. The adapter reads
/// no clock of its own.
///
/// **Bounds and scores.**
/// - An infinite bound is written `NULL`, with its `censor_kind`.
/// - A `zero_mass` row writes `log_score` `NULL` and keeps `zero_mass = true`.
/// - `_scores` reports `n_zero_mass`, and a slice with `n_zero_mass > 0` is never ranked on
///   log score.
/// - A prediction's `score_levels` are read from its winning score's run only (join on
///   `run_id`): a re-scored version with another level grid leaves the old grid's rows behind,
///   and no reader may show them.
/// - A score row of kind `closed` is a retraction: a scored id (any producer's prediction or
///   a reference) whose own observation or one it reads changed this run and that no longer
///   gives a score row (its observation turned `missing` or `closed`, an occurrence interval
///   no longer decides the outcome, a `given:` occurrence turned not occurred, or a seasonal
///   reference's past became unusable). It supersedes the id's earlier score under the
///   dedupe above, its
///   `residual`, `point`, `y_ref` and every other metric are written `NULL`, and it carries no
///   `score_levels`; a reader drops a prediction whose winning score is a retraction, its level
///   rows included.
/// - NaN never crosses the wire.
///
/// **`committed`** is the only read in a run (§11.2 step 3). Its [`Prior`]:
/// - `observations`: exactly one row per key with `t ∈ [obs_from, to]`, its newest version;
///   L1 dedupes against it;
/// - `first_settled`: for a target in `first_seen`, exactly one row per such key that has a
///   settled version, its earliest (`observed_at`, then `written_at`, then `run_id`; any kind
///   but `unsettled`), even when it is also the newest. Scoring scores a first-seen target
///   against it (§8.1). The two roles are separate fields, never told apart by list order;
/// - predictions: the newest version of each prediction with `t ∈ [from, to]`, plus warehouse
///   producers' predictions issued in `[warehouse_issued_from_us, warehouse_issued_to_us]`;
/// - `scored`: per prediction, the winning score's `obs_version` and `pred_recorded_at` (the
///   prediction version it scored; a re-send with changed values is a newer version and
///   re-scores), over score rows with `t ∈ [obs_from, to]`, references included. A winner of
///   kind `closed` (a retraction) stays in it: the engine retracts or re-scores only an id it
///   finds there, so a dropped retraction would leave a restored observation unscored;
/// - `entity_first_t`: as its [`Prior`] field states;
/// - state, one row per (series, t, feature), its newest version (`written_at`, then `run_id`),
///   the union of:
///   - the values at their predictions' `issued_at`, even before the window;
///   - every committed value for the window's series over the warehouse issue range (a pulled
///     row's support reads it, and fails closed without it);
///   - every key with `t ∈ [from, to]`, whatever its `available_at` and whether or not its
///     series has an observation or a prediction (L1 dedupes state against these and keeps a
///     key's first `available_at`, so a missing key would be re-appended);
/// - all committed decision versions for `t ∈ [from, to]`;
/// - the world's support bins, newest per (producer, model version), as
///   [`AirhouseStore::support`] picks them.
#[async_trait::async_trait]
pub trait AirhouseStore: Send + Sync {
    /// The step-3 read: the only Airhouse read in a score run.
    async fn committed(&self, s: &ReadScope) -> Result<Prior, PortError>;

    /// Per (`series[i]`, `as_of_us[i]`) and listed feature: first keep the committed values
    /// available at or before that instant, then take the one with the latest `t` (a later
    /// step that became available earlier wins); a feature with none is absent.
    /// `available_at` is the stored `state_values` column, computed once when the value is
    /// written: it already includes any declared `available_lag` (design §11.1), so this
    /// filter uses it as-is and every reader agrees on when a value became visible.
    async fn state_at(&self, q: &StateQuery) -> Result<StateBatch, PortError>;

    /// The support bins of each listed producer: the newest per (producer, model version), by
    /// `fitted_at`, then `written_at`, then `run_id`. A producer's other model versions are
    /// kept beside it, so a row is checked against the bins of its own version.
    async fn support(
        &self,
        workspace_id: Uuid,
        world: &str,
        producers: &[Arc<str>],
    ) -> Result<Vec<SupportBins>, PortError>;

    /// The newest committed version of each listed prediction, one batch per level grid.
    async fn predictions_by_id(
        &self,
        workspace_id: Uuid,
        world: &str,
        ids: &[[u8; 16]],
    ) -> Result<Vec<PredictionBatch>, PortError>;

    /// Every committed version of each listed decision key, sorted by key then `recorded_at`,
    /// so the writer can flag a mutation against the first-seen version.
    async fn decisions_by_key(
        &self,
        workspace_id: Uuid,
        world: &str,
        world_kind: WorldKind,
        keys: &[DecisionKey],
    ) -> Result<DecisionBatch, PortError>;

    /// Appends every batch under `run.run_id`, and `rows.findings` to the `checks` table.
    /// Nothing is visible until [`AirhouseStore::commit`]. Idempotent on `run_id`: a second
    /// append under a run id that already appended is ignored, so a run's rows are its first
    /// append's and no row is ever visible twice. The engine appends at most one row per
    /// logical key (§10.2) per run, so no two rows of one run ever tie the dedupe, which has
    /// nothing after `run_id` to break it.
    async fn append(&self, run: &RunRef, rows: &RunRows<'_>) -> Result<(), PortError>;

    /// Writes the `run_commits` marker, last. Idempotent on `run_id`: committing again adds no
    /// marker and makes no row visible twice.
    async fn commit(&self, run: &RunRef, c: &CommitInfo) -> Result<(), PortError>;
}
