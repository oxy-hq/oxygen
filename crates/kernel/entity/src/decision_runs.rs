//! `decision_runs` — one row per run of a decision: lifecycle, the hashes that pin what it
//! ran against, its budgets and progress.

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

// No `Eq`: `ModelEx` holds the run's scenario metrics, which carry floats.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "decision_runs")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub run_id: Uuid,
    pub workspace_id: Uuid,
    pub revision_id: Uuid,
    pub decision_name: String,
    pub app_slug: Option<String>,
    pub environment: Option<String>,
    /// `optimize` | `evaluate` | `backtest`.
    pub mode: String,
    /// `queued` | `running` | `done` | `partial` | `failed` | `cancelled`.
    pub status: String,
    /// A `u64` bit-cast to `i64` (Postgres has no unsigned type).
    pub seed: i64,
    pub spec_hash: String,
    /// The control schema's revision id plus its file sha256.
    pub control_schema_revision: Option<String>,
    /// sha256 of the artifact bytes.
    pub module_hash: String,
    pub initial_state_hash: String,
    pub current_parameters_hash: String,
    pub inputs_as_of: Json,
    /// The resolved bounds searched.
    pub parameter_space: Json,
    pub budgets: Json,
    pub request: Json,
    pub sensitivity: Option<Json>,
    /// What the run says about its platform inputs (flags, observable steps, negative
    /// draws), written with its results: `null` for a run with only `custom` inputs, and
    /// for one that failed or was cancelled (no results, so no notes).
    pub input_notes: Option<Json>,
    /// A backtest's report: the then-live run's simulated outputs against their actual
    /// measures per entity and in total, the counterfactual candidates' totals, and the
    /// causal edges used. `null` for every other mode, and for a backtest that ended
    /// without results.
    pub backtest: Option<Json>,
    /// The entity keys the run simulates, pinned when it is first prepared: a re-claim
    /// reuses them, and the reach check compares a caller's reach against them. `null`
    /// until then.
    pub entities: Option<Json>,
    /// The slugs of the apps whose build listed the decision when the run was queued, as a
    /// JSON array (GIN-indexed): who besides its starter may see the run. `null` on a run an
    /// earlier deploy queued, which is read through its `request` instead.
    pub listed_apps: Option<Json>,
    /// The backtest series the run is a window of (`request.series.id`), indexed with the
    /// workspace. `null` for every other run, and on a window an earlier deploy queued.
    pub series_id: Option<Uuid>,
    /// The queue claim of the attempt that holds the run (DE-07): set by each claim, only
    /// ever upward, and required by every write an attempt makes. `null` until a claim by a
    /// deploy that fences.
    pub claim_epoch: Option<i64>,
    /// When the run's inputs were read (plan 4, Call 64): the newest loader `read_at` among
    /// `inputs_as_of`, pinned with them. A recorded forecast's step `k` is `k` steps after
    /// the period holding it. `null` before the pin, and on a run an earlier deploy pinned.
    pub issued_at: Option<DateTimeWithTimeZone>,
    pub batches_done: i32,
    pub batches_planned: Option<i32>,
    pub partial_reason: Option<String>,
    pub detail_status: Option<String>,
    pub error: Option<String>,
    pub queued_at: DateTimeWithTimeZone,
    pub started_at: Option<DateTimeWithTimeZone>,
    pub finished_at: Option<DateTimeWithTimeZone>,
    /// When decision retention removed the run's per-scenario totals
    /// (`decision_run_scenario_metrics`); `null` while they are kept.
    pub metrics_pruned_at: Option<DateTimeWithTimeZone>,
    /// When decision retention removed the run's Airhouse detail; `null` while it is kept.
    pub detail_pruned_at: Option<DateTimeWithTimeZone>,
    #[sea_orm(has_many)]
    #[serde(skip)]
    pub decision_run_candidates: HasMany<super::decision_run_candidates::Entity>,
    #[sea_orm(has_many)]
    #[serde(skip)]
    pub decision_run_scenario_metrics: HasMany<super::decision_run_scenario_metrics::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
