//! The control plane: the clock, compiled definitions, the run ledger, effects and the model
//! registry. `oxy-api-airdynamic` implements these (`Postgres*`) over Oxy's Postgres, on the domain-owned entities in
//! `oxy_airdynamic::entities` (design §10.2, Call 55). None of them carries an org fact (no entity key, no
//! measured value): those are the [`super::store::AirhouseStore`]'s.

use super::PortError;
use super::store::RunRef;
use crate::batch::KeyedEffect;
use crate::rows::CheckSummary;
use oxy_airdynamic_wire::codes::WorldKind;
use oxy_airdynamic_wire::world::WorldDef;
use std::sync::Arc;
use uuid::Uuid;

/// The only source of "now" in the engine. Every timestamp a run writes or compares
/// (`recorded_at`, `observed_at`, windows, leases) comes from here, so a fixed clock makes a
/// run bit-reproducible.
pub trait Clock: Send + Sync {
    /// UTC microseconds since the Unix epoch.
    fn now_us(&self) -> i64;
}

/// One queued `airdynamic_score` task (design §11.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreJob {
    pub workspace_id: Uuid,
    pub world: Arc<str>,
    pub world_kind: WorldKind,
    /// A rescore: overrides the window's `from`, in grain steps (design §11.2 step 2).
    pub force_from: Option<i64>,
}

/// The production build of a world's module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleBuild {
    pub id: Arc<str>,
    /// The `schema_hash` the build was compiled against; must equal the definition's.
    pub schema_hash: [u8; 16],
    /// The build-store namespace the build's `world.js` is stored under
    /// (`airdynamic_builds.store_key`); `None` for the built-in build, or a stored key that
    /// does not parse, which the module runner refuses.
    pub store_key: Option<Uuid>,
}

impl ModuleBuild {
    /// The build of an `observe: exact` world: nothing is published, so its `schema_hash` is
    /// the compiled world's own and it can never mismatch.
    pub fn builtin(schema_hash: [u8; 16]) -> Self {
        Self {
            id: Arc::from("builtin"),
            schema_hash,
            store_key: None,
        }
    }
}

/// A held lease on the watermark row, and what the run resolves from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub run_id: Arc<str>,
    /// The promoted compiled revision.
    pub revision: Arc<str>,
    /// The production build (`airdynamic_environments`); `None` before one is published, which
    /// only an `observe: exact` world runs without.
    pub build: Option<ModuleBuild>,
    /// The live watermark, in grain steps; `None` before the first run.
    pub watermark: Option<i64>,
    /// UTC micros the lease expires.
    pub lease_until_us: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimOutcome {
    Claimed(Claim),
    /// Another run holds an unexpired lease; re-queue after `retry_after_us`.
    Busy {
        retry_after_us: i64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdvanceOutcome {
    Advanced,
    /// The claim no longer holds the lease (it expired, and possibly another run claimed it).
    /// Nothing was written.
    LeaseLost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StampOutcome {
    /// The run's write time, recorded as the world's last stamp.
    Stamped(i64),
    /// The claim no longer holds the lease. Nothing was written.
    LeaseLost,
}

/// The run ledger: the single-flight lease, the watermark and the per-run check summaries.
///
/// `PostgresRunLedger` (`oxy-api-airdynamic`) implements it over the domain-owned entities for `airdynamic_watermarks` (the lease
/// columns `run_id`, `lease_owner`, `lease_until`, beside `live_watermark`) and
/// `airdynamic_check_summaries`, in `oxy_airdynamic::entities`. The claim's revision is
/// the promoted compiled revision, and its build is the production row of
/// `airdynamic_environments`.
///
/// **There is no release call.** A run that fails before [`RunLedger::advance`] (not compiled,
/// a build mismatch, any port or kernel error) keeps its lease until `lease_until` passes;
/// until then every retry's claim is `Busy`, which is why `RunError::Busy` is retryable.
#[async_trait::async_trait]
pub trait RunLedger: Send + Sync {
    /// One conditional write per (workspace, world, world_kind): it succeeds only when the
    /// lease is free or expired, sets a fresh `run_id` and `lease_until`, and returns the
    /// watermark with the revision and build. A held, unexpired lease answers `Busy` with the
    /// time left on it. The `run_id` is the ledger's, never `Uuid::new_v4` in the engine.
    async fn claim(&self, job: &ScoreJob) -> Result<ClaimOutcome, PortError>;

    /// One write, conditional on `claim` still holding an unexpired lease. It sets the
    /// watermark to `max(stored, watermark)`, so it never moves backward, and releases the
    /// lease. A lower `watermark` still answers `Advanced` (and releases). A claim that no
    /// longer holds the lease gets `LeaseLost` and changes nothing.
    async fn advance(
        &self,
        job: &ScoreJob,
        claim: &Claim,
        watermark: i64,
    ) -> Result<AdvanceOutcome, PortError>;

    /// One write, conditional on `claim` still holding an unexpired lease: the run's write time
    /// becomes `max(now_us, last + 1)` over the world's last recorded stamp (`now_us` alone
    /// before the first), it is recorded as the new last stamp, and it is returned. Recorded
    /// whether or not the run later advances, so a run that commits and then loses its lease
    /// still raises the floor. A claim that no longer holds the lease gets `LeaseLost` and
    /// changes nothing. `now_us` is the engine's `Clock`: the ledger reads none of its own for
    /// this. `PostgresRunLedger` stores the stamp beside `live_watermark` on the `airdynamic_watermarks` row.
    ///
    /// **Atomic.** The lease check, the read of the last stamp and the write are one statement,
    /// or run under a row lock, never read-then-write: two runs racing a stale read would get
    /// equal stamps. In Postgres, for example: `UPDATE airdynamic_watermarks SET written_at =
    /// GREATEST($now, written_at + 1) WHERE <row key> AND run_id = $claim AND lease_until >
    /// now() RETURNING written_at` (no row back is `LeaseLost`; `written_at` NULL before the
    /// first stamp takes `$now`).
    async fn stamp(
        &self,
        job: &ScoreJob,
        claim: &Claim,
        now_us: i64,
    ) -> Result<StampOutcome, PortError>;

    /// One row per summary entry, keyed (workspace, world, world_kind, run_id, check, target,
    /// producer), idempotent on that key: recording a run's summary again leaves one row per
    /// key. Called for score and ingest runs alike. The rows carry no entity key and no
    /// value, so they may sit in Oxy's Postgres; the per-series detail is the store's
    /// `checks` table. Not conditional on the lease: a score run records its summary after its
    /// commit marker, and must be able to when its lease expired between the two (it then
    /// answers `LeaseLost` at `advance`).
    async fn record_checks(&self, run: &RunRef, s: &CheckSummary) -> Result<(), PortError>;
}

/// The score run's [`RunRef::written_at_us`], from [`RunLedger::stamp`] at the run's clock
/// reading: strictly greater than every earlier stamp of the world, advanced or not, so
/// strictly greater than any row an earlier score run committed.
///
/// Score dedupe breaks an `obs_observed_at` tie on `scored_at` (this value), then `run_id`. A
/// retraction or a dependency re-score ties the score it supersedes on `obs_observed_at`, so it
/// must win on `scored_at`; a frozen clock, or one pod's clock behind another's, would leave the
/// winner to `run_id`, which carries no order. Call it once per run, under the claim, before
/// the first `append` (as `run_world` does). The stamp is recorded before any row is written,
/// so a run that commits and then loses its lease (or crashes) before `advance` still raises
/// the floor. `LeaseLost` means the run must stop before appending.
pub async fn score_written_at(
    ledger: &dyn RunLedger,
    clock: &dyn Clock,
    job: &ScoreJob,
    claim: &Claim,
) -> Result<StampOutcome, PortError> {
    ledger.stamp(job, claim, clock.now_us()).await
}

/// A world compiled at a revision.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledWorld {
    pub def: WorldDef,
    pub revision: Arc<str>,
    pub schema_hash: [u8; 16],
}

/// The worlds at a promoted revision, split by whether this binary compiles them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PromotedWorlds {
    pub worlds: Vec<CompiledWorld>,
    /// Names of the worlds the revision holds that this binary cannot use.
    pub not_compiled: Vec<String>,
}

/// Compiled world definitions. `PostgresDefinitionStore` reads one `airdynamic_definitions` row (in the central
/// `entity` crate) by (workspace, revision, world). `None` means not compiled at that revision yet,
/// which the run answers with the retryable `RunError::NotCompiled`.
#[async_trait::async_trait]
pub trait DefinitionStore: Send + Sync {
    async fn load(
        &self,
        workspace_id: Uuid,
        revision: &str,
        world: &str,
    ) -> Result<Option<CompiledWorld>, PortError>;

    /// Every world at the workspace's promoted revision, by world name: the ones this binary
    /// compiles in [`PromotedWorlds::worlds`], the names of the ones it cannot (the row no
    /// longer parses, or its `schema_hash` drifted) in [`PromotedWorlds::not_compiled`]. Both
    /// empty when no revision is promoted or it holds no world. One stale world does not hide
    /// the others: the caller works on the compiled ones, then reports the rest as retryable
    /// (a recompile fixes them). A database or I/O error is `PortError`. No default: an empty
    /// one would fail open.
    async fn promoted_worlds(&self, workspace_id: Uuid) -> Result<PromotedWorlds, PortError>;
}

/// Executes a run's keyed effects (design §11.2 step 10), at least once.
///
/// For each effect, while the run holds its lease: insert its `effect_key` row as `pending`
/// with this `run_id` (a unique insert, `airdynamic_effect_keys`); execute it; mark it `done`.
/// A `done` key is skipped. A `pending` key is taken over only when its claimant no longer
/// holds the lease (presumed crashed), so an effect repeats only after an interrupted first
/// attempt. Checking for the key and then executing is not enough: a stalled run and the new
/// lease holder would both execute it. Phase 1 records `notify` and `request_refit` rather
/// than delivering them.
#[async_trait::async_trait]
pub trait EffectSink: Send + Sync {
    async fn execute(&self, run: &RunRef, effects: &[KeyedEffect]) -> Result<(), PortError>;
}

/// A model's identity in the registry: one row per distinct value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModelIdentity {
    pub world: Arc<str>,
    pub producer: Arc<str>,
    pub model_version: Arc<str>,
    pub config_hash: Arc<str>,
}

/// The model registry. `PostgresModelRegistry` upserts `airdynamic_models` on first sight.
/// The registry carries identity only, never an org fact.
#[async_trait::async_trait]
pub trait ModelRegistry: Send + Sync {
    /// One id per input, in input order; the same identity gets the same id on every call,
    /// duplicates within one call included.
    async fn upsert(
        &self,
        workspace_id: Uuid,
        ids: &[ModelIdentity],
    ) -> Result<Vec<Uuid>, PortError>;
}
