//! The L0 world file (`*.dynamic.yml`): its model, `parse_world` and `schema_hash`.
//!
//! It lives in the wire crate so `oxy-compile` can parse at push time. `parse_world` checks
//! shape only; resolving a measure name against the semantic model is the compiler's job.

use crate::error::WireError;
use crate::hash::{Encoder, h128};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

mod check;

fn de_dur<'de, D: Deserializer<'de>>(d: D) -> Result<Duration, D::Error> {
    let s = String::deserialize(d)?;
    humantime::parse_duration(&s).map_err(serde::de::Error::custom)
}

fn de_dur_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Duration>, D::Error> {
    Option::<String>::deserialize(d)?
        .map(|s| humantime::parse_duration(&s).map_err(serde::de::Error::custom))
        .transpose()
}

fn de_dur_map<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<String, Duration>, D::Error> {
    BTreeMap::<String, String>::deserialize(d)?
        .into_iter()
        .map(|(k, v)| {
            let v = humantime::parse_duration(&v).map_err(serde::de::Error::custom)?;
            Ok((k, v))
        })
        .collect()
}

/// A time step of a stage's grain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Hour,
    Day,
    Week,
}

impl Step {
    /// The snake_case name serde reads, and `schema_hash` hashes.
    pub fn name(self) -> &'static str {
        match self {
            Step::Hour => "hour",
            Step::Day => "day",
            Step::Week => "week",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    #[default]
    Quantity,
    Occurrence,
}

impl TargetKind {
    /// The snake_case name serde reads, and `schema_hash` hashes.
    pub fn name(self) -> &'static str {
        match self {
            TargetKind::Quantity => "quantity",
            TargetKind::Occurrence => "occurrence",
        }
    }
}

/// A reference forecast every producer is compared against (design §8.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceKind {
    Zero,
    /// Needs a `season` on every stage a target lives on.
    SeasonalNaive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProducerSource {
    Push,
    Warehouse,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrainDef {
    pub entity: String,
    pub time: String,
    pub step: Step,
    #[serde(default)]
    pub timezone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageDef {
    pub name: String,
    pub grain: GrainDef,
    #[serde(default)]
    pub context: Vec<String>,
    #[serde(default)]
    pub state: Vec<String>,
    #[serde(default)]
    pub action: Vec<String>,
    #[serde(default)]
    pub reward: Vec<String>,
    #[serde(default)]
    pub derived: Vec<String>,
    #[serde(default)]
    pub auxiliary: Vec<String>,
    /// Not hashed.
    #[serde(default)]
    pub support_pairs: Vec<[String; 2]>,
    /// Not hashed.
    #[serde(default)]
    pub group: Option<String>,
    /// Steps per season. Not hashed.
    #[serde(default)]
    pub season: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetDef {
    pub name: String,
    pub stage: String,
    pub actual: String,
    /// `[lo, hi]`; YAML `.inf` is +infinity.
    pub support: [f64; 2],
    #[serde(default)]
    pub value_weight: Option<String>,
    #[serde(default)]
    pub kind: TargetKind,
    #[serde(default)]
    pub given: Option<String>,
    #[serde(default)]
    pub first_seen: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProducerDef {
    pub name: String,
    pub source: ProducerSource,
    /// Push producers.
    #[serde(default)]
    pub targets: Option<Vec<String>>,
    /// Push producers: which measure feeds each target (`target -> view.measure`). Not part
    /// of `schema_hash`: it maps Oxygen's own series onto targets, it does not shape them.
    #[serde(default)]
    pub from: BTreeMap<String, String>,
    /// Warehouse producers.
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub rows: Option<Vec<String>>,
    #[serde(default)]
    pub issued_at: Option<String>,
    #[serde(default)]
    pub model_version: Option<String>,
    #[serde(default, deserialize_with = "de_dur_map")]
    pub available_lag: BTreeMap<String, Duration>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionsDef {
    pub source: String,
    pub recommended: String,
    pub taken: String,
    #[serde(default)]
    pub propensity: Option<String>,
    #[serde(default)]
    pub arm: Option<String>,
    #[serde(default)]
    pub policy_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventDef {
    pub name: String,
    pub target: String,
    #[serde(deserialize_with = "de_dur")]
    pub lead_time: Duration,
    pub foresight_threshold: f64,
}

fn default_coverage_floor() -> f64 {
    0.8
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScoringDef {
    pub schedule: String,
    #[serde(deserialize_with = "de_dur")]
    pub observation_lag: Duration,
    #[serde(deserialize_with = "de_dur")]
    pub settle_after: Duration,
    #[serde(default = "default_coverage_floor")]
    pub coverage_floor: f64,
    #[serde(default)]
    pub references: Vec<ReferenceKind>,
    #[serde(default, deserialize_with = "de_dur_opt")]
    pub restatement_lookback: Option<Duration>,
    pub horizons: Vec<u32>,
    pub coverage: Vec<f64>,
}

fn default_cusum_horizons() -> Vec<u32> {
    vec![1, 7, 14]
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CusumDef {
    pub shift_sd: f64,
    pub arl0_steps: u32,
    pub close_after: u32,
    #[serde(default = "default_cusum_horizons")]
    pub horizons: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lag1Def {
    pub fdr: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SupportDetectorDef {
    pub bins: u16,
    pub tail: f64,
    pub min_count: u64,
    #[serde(deserialize_with = "de_dur")]
    pub window: Duration,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DetectorDefs {
    #[serde(default)]
    pub cusum: Option<CusumDef>,
    #[serde(default)]
    pub lag1: Option<Lag1Def>,
    #[serde(default)]
    pub support: Option<SupportDetectorDef>,
}

/// How a world without a module observes its targets. `exact` is the only mode: the actual
/// is the value, to the bound, and a null is `missing`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObserveMode {
    Exact,
}

/// A parsed world file. `revision` and the stored `schema_hash` are the caller's to set.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldDef {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// The world's TypeScript module; exactly one of `module` and `observe` is set.
    #[serde(default)]
    pub module: Option<String>,
    /// `exact`: no module, the built-in `observe` scores the world (design §9.3). Neither
    /// this nor `module` enters `schema_hash`.
    #[serde(default)]
    pub observe: Option<ObserveMode>,
    #[serde(default)]
    pub params: BTreeMap<String, serde_yaml::Value>,
    pub stages: Vec<StageDef>,
    pub targets: Vec<TargetDef>,
    #[serde(default)]
    pub producers: Vec<ProducerDef>,
    #[serde(default)]
    pub decisions: Option<DecisionsDef>,
    #[serde(default)]
    pub events: Vec<EventDef>,
    pub scoring: ScoringDef,
    #[serde(default)]
    pub detectors: DetectorDefs,
    /// Phase 1b; kept opaque.
    #[serde(default)]
    pub sim: Option<serde_yaml::Value>,
    /// Set by the caller; `parse_world` leaves it empty.
    #[serde(skip)]
    pub revision: String,
}

/// Parses and shape-checks a world file. Measure names are not resolved here.
pub fn parse_world(yaml: &str) -> Result<WorldDef, WireError> {
    let w: WorldDef =
        serde_yaml::from_str(yaml).map_err(|e| check::refuse("<root>", e.to_string()))?;
    check::world(&w)?;
    Ok(w)
}

fn put_list(e: &mut Encoder, xs: &[String]) {
    e.bytes(&(xs.len() as u32).to_le_bytes());
    for x in xs {
        e.str(x);
    }
}

fn put_opt(e: &mut Encoder, x: Option<&str>) {
    match x {
        None => e.u8(0),
        Some(s) => {
            e.u8(1);
            e.str(s);
        }
    }
}

fn put_stage(e: &mut Encoder, s: &StageDef) {
    e.str(&s.name);
    e.str(&s.grain.entity);
    e.str(&s.grain.time);
    e.str(s.grain.step.name());
    put_opt(e, s.grain.timezone.as_deref());
    for l in [
        &s.context,
        &s.state,
        &s.action,
        &s.reward,
        &s.derived,
        &s.auxiliary,
    ] {
        put_list(e, l);
    }
}

fn put_target(e: &mut Encoder, t: &TargetDef) {
    e.str(&t.name);
    e.str(&t.stage);
    e.str(&t.actual);
    e.f64(t.support[0]);
    e.f64(t.support[1]);
    e.str(t.kind.name());
    put_opt(e, t.given.as_deref());
    e.u8(u8::from(t.first_seen));
}

/// The hash of everything a stored prediction's meaning depends on.
///
/// Encoding (all through `Encoder`; integers little-endian):
/// - a string is `Encoder::str` (u32 LE byte length, then UTF-8);
/// - a list is a u32 LE item count, then the items;
/// - an `Option` is a u8 tag (0 none, 1 some), then the value when some;
/// - an f64 is `Encoder::f64` (`-0.0` as `0.0`); a bool is a u8 (0 or 1);
/// - an enum is its snake_case name as a string.
///
/// Stage, in order: name; grain (entity, time, step name, timezone as an Option);
/// then the lists context, state, action, reward, derived, auxiliary.
///
/// Target, in order: name, stage, actual, support lo, support hi, kind, given (Option),
/// first_seen (u8).
///
/// The body is the count-prefixed list of stages, then the count-prefixed list of targets;
/// the result is `h128` of it. Params, scoring, detectors, producers, schedules and a
/// stage's `support_pairs`, `group` and `season` do not enter it.
pub fn schema_hash(d: &WorldDef) -> [u8; 16] {
    let mut e = Encoder::new();
    e.bytes(&(d.stages.len() as u32).to_le_bytes());
    d.stages.iter().for_each(|s| put_stage(&mut e, s));
    e.bytes(&(d.targets.len() as u32).to_le_bytes());
    d.targets.iter().for_each(|t| put_target(&mut e, t));
    h128(&e.finish())
}
