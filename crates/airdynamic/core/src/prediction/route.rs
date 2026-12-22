//! Routes one queued [`RecordCommand`] onto one world: which targets a row feeds, which entity
//! it is about, and which step it lands on (plan 4, R3 to R6). Pure: it builds the
//! [`ProducerRows`] the one writer, [`super::record_predictions`], records, and writes nothing.
//!
//! [`ProducerRows`] carries one level list for all its rows, so the first routed row fixes the
//! levels and a later row with other levels is skipped as [`SkipReason::BadDist`]. A monitor
//! command is all [`BAND_LEVELS`]; a decision command repeats one level list.

use crate::batch::TargetId;
use crate::grain::{Grain, grain_of, local_to_step, to_step};
use crate::normal::norm_ppf;
use crate::rows::ProducerRows;
use chrono::NaiveDateTime;
use oxy_airdynamic_wire::command::{
    At, CommandGrain, CommandRow, Dist, PERIOD_FORMAT, RecordCommand,
};
use oxy_airdynamic_wire::world::{ProducerDef, ProducerSource, StageDef, TargetDef, WorldDef};
use std::collections::BTreeMap;
use std::sync::Arc;

/// `DEFAULT_LEVELS` plus the 95% band's tails, ascending: the levels a normal band expands to.
pub const BAND_LEVELS: [f64; 11] = [
    0.025, 0.05, 0.10, 0.15, 0.25, 0.5, 0.75, 0.85, 0.90, 0.95, 0.975,
];

/// Why a command row was not routed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    NoProducer,
    NoTarget,
    GrainMismatch,
    NoEntity,
    FilteredSeries,
    BadPeriod,
    BadDist,
}

impl SkipReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoProducer => "no_producer",
            Self::NoTarget => "no_target",
            Self::GrainMismatch => "grain_mismatch",
            Self::NoEntity => "no_entity",
            Self::FilteredSeries => "filtered_series",
            Self::BadPeriod => "bad_period",
            Self::BadDist => "bad_dist",
        }
    }
}

/// The rows one world takes from a command, and each command row that fed none of them (its
/// index in `cmd.rows`, and why).
#[derive(Debug, Clone)]
pub struct Routed {
    pub rows: ProducerRows,
    pub skipped: Vec<(usize, SkipReason)>,
}

/// One routed row's columns, before it joins the [`ProducerRows`].
struct Cells {
    target: TargetId,
    entity: Arc<str>,
    t: i64,
    issued_at: i64,
    levels: Vec<f64>,
    q: Vec<f64>,
    point: Option<f64>,
}

/// Maps `cmd` onto `def`. A row naming several targets yields one row per target; a row that
/// yields none is listed in `skipped` with the first reason a target refused it. A row with
/// several targets is listed only if every target refuses it: a partial failure is dropped
/// silently.
pub fn route_command(def: &WorldDef, cmd: &RecordCommand) -> Routed {
    let mut out = empty_rows(cmd);
    let mut skipped = Vec::new();
    let producer = push_producer(def, &cmd.producer);
    for (i, row) in cmd.rows.iter().enumerate() {
        let result = match producer {
            Some(p) => route_row(def, p, cmd, row),
            None => Err(SkipReason::NoProducer),
        };
        match result.and_then(|cells| append_all(&mut out, cmd, cells)) {
            Ok(()) => {}
            Err(why) => skipped.push((i, why)),
        }
    }
    Routed { rows: out, skipped }
}

fn empty_rows(cmd: &RecordCommand) -> ProducerRows {
    ProducerRows {
        producer: Arc::from(cmd.producer.as_str()),
        target: vec![],
        entity: vec![],
        t: vec![],
        issued_at: vec![],
        model_version: vec![],
        config_hash: vec![],
        levels: vec![],
        q: vec![],
        point: vec![],
        prob: vec![],
        epistemic_sd: vec![],
        features: BTreeMap::new(),
        feature_available_at: BTreeMap::new(),
    }
}

/// The world's `source: push` producer called `name`.
fn push_producer<'a>(def: &'a WorldDef, name: &str) -> Option<&'a ProducerDef> {
    def.producers
        .iter()
        .find(|p| p.name == name && p.source == ProducerSource::Push)
}

/// The cells a row yields for every target it feeds; the first refusal when none yields.
fn route_row(
    def: &WorldDef,
    producer: &ProducerDef,
    cmd: &RecordCommand,
    row: &CommandRow,
) -> Result<Vec<Cells>, SkipReason> {
    let candidates = candidates(def, producer, &row.series);
    if candidates.is_empty() {
        return Err(SkipReason::NoTarget);
    }
    let mut cells = Vec::new();
    let mut first_err = None;
    for (target, stage) in candidates {
        match cells_for(target, stage, cmd, row) {
            Ok(c) => cells.push(c),
            Err(why) => {
                first_err.get_or_insert(why);
            }
        }
    }
    match (cells.is_empty(), first_err) {
        (true, Some(why)) => Err(why),
        _ => Ok(cells),
    }
}

/// The producer's targets that map the series, with their stages. A target with no `from`
/// entry maps the series of its own name.
fn candidates<'a>(
    def: &'a WorldDef,
    producer: &ProducerDef,
    series: &str,
) -> Vec<(&'a TargetDef, &'a StageDef)> {
    let names = producer.targets.as_deref().unwrap_or_default();
    names
        .iter()
        .filter(|n| producer.from.get(*n).map_or(n.as_str(), String::as_str) == series)
        .filter_map(|n| def.targets.iter().find(|t| &t.name == n))
        .filter_map(|t| {
            let stage = def.stages.iter().find(|s| s.name == t.stage)?;
            Some((t, stage))
        })
        .collect()
}

fn cells_for(
    target: &TargetDef,
    stage: &StageDef,
    cmd: &RecordCommand,
    row: &CommandRow,
) -> Result<Cells, SkipReason> {
    let grain = stage_grain(stage, &cmd.grain)?;
    let entity = entity_of(&row.dims, &stage.grain.entity)?;
    let issued_at = row.issued_at_us.unwrap_or(cmd.issued_at_us);
    let t = step_of(&row.at, &grain, issued_at)?;
    let (levels, q, point) = expand(&row.dist, target.support)?;
    Ok(Cells {
        target: TargetId::from(target.name.as_str()),
        entity: Arc::from(entity),
        t,
        issued_at,
        levels,
        q,
        point,
    })
}

/// R4: the stage's grain when the command's step (and timezone, if given) equals it.
fn stage_grain(stage: &StageDef, want: &CommandGrain) -> Result<Grain, SkipReason> {
    let zone = stage.grain.timezone.as_deref().unwrap_or("UTC");
    let same_zone = want
        .timezone
        .as_deref()
        .is_none_or(|tz| same_zone(tz, zone));
    if stage.grain.step != want.step || !same_zone {
        return Err(SkipReason::GrainMismatch);
    }
    grain_of(&stage.grain).map_err(|_| SkipReason::GrainMismatch)
}

/// Whether two IANA names are one zone: compared as parsed `chrono_tz::Tz` values, else (one
/// side unparseable) as strings.
///
/// chrono-tz 0.10 keeps every link as a variant of its own (`Etc/UTC` is not `UTC`,
/// `US/Pacific` is not `America/Los_Angeles`, and `name()` echoes the link) and exposes no
/// link table, so a link still differs from its target here.
fn same_zone(a: &str, b: &str) -> bool {
    match (a.parse::<chrono_tz::Tz>(), b.parse::<chrono_tz::Tz>()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// R3: the entity, when `dims` is exactly `{entity_key: v}`.
fn entity_of<'a>(
    dims: &'a BTreeMap<String, String>,
    entity_key: &str,
) -> Result<&'a str, SkipReason> {
    if dims.is_empty() {
        return Err(SkipReason::NoEntity);
    }
    match (dims.len(), dims.get(entity_key)) {
        (1, Some(v)) => Ok(v),
        _ => Err(SkipReason::FilteredSeries),
    }
}

/// R5: the step the row lands on, in the world's own timezone.
fn step_of(at: &At, grain: &Grain, issued_at: i64) -> Result<i64, SkipReason> {
    match at {
        At::PeriodStart { local } => NaiveDateTime::parse_from_str(local, PERIOD_FORMAT)
            .map(|l| local_to_step(grain, l))
            .map_err(|_| SkipReason::BadPeriod),
        At::Offset { k } => Ok(to_step(grain, issued_at) + i64::from(*k)),
    }
}

/// R6: the row's `(levels, q, point)`. A band expands over [`BAND_LEVELS`] and clips to the
/// target's support; quantiles pass through as the run computed them.
fn expand(dist: &Dist, support: [f64; 2]) -> Result<(Vec<f64>, Vec<f64>, Option<f64>), SkipReason> {
    match dist {
        Dist::NormalBand {
            mean,
            lo,
            hi,
            level,
        } => {
            let ok = [mean, lo, hi].iter().all(|v| v.is_finite())
                && hi >= lo
                && *level > 0.0
                && *level < 1.0;
            if !ok {
                return Err(SkipReason::BadDist);
            }
            let sigma = (hi - lo) / (2.0 * norm_ppf((1.0 + level) / 2.0));
            let q = BAND_LEVELS
                .iter()
                .map(|&l| (mean + sigma * norm_ppf(l)).clamp(support[0], support[1]))
                .collect();
            Ok((BAND_LEVELS.to_vec(), q, Some(*mean)))
        }
        Dist::Quantiles { levels, q } => {
            if !Dist::quantiles_ok(levels, q) {
                return Err(SkipReason::BadDist);
            }
            Ok((levels.clone(), q.clone(), None))
        }
    }
}

fn append_all(
    out: &mut ProducerRows,
    cmd: &RecordCommand,
    cells: Vec<Cells>,
) -> Result<(), SkipReason> {
    let fits = |c: &Cells| out.is_empty() || out.levels == c.levels;
    if !cells.iter().all(fits) {
        return Err(SkipReason::BadDist);
    }
    cells.into_iter().for_each(|c| append(out, cmd, c));
    Ok(())
}

fn append(out: &mut ProducerRows, cmd: &RecordCommand, c: Cells) {
    if out.is_empty() {
        out.levels = c.levels;
    }
    out.target.push(c.target);
    out.entity.push(c.entity);
    out.t.push(c.t);
    out.issued_at.push(c.issued_at);
    out.model_version
        .push(Arc::from(cmd.model_version.as_str()));
    out.config_hash.push(Arc::from(cmd.config_hash.as_str()));
    out.q.extend(c.q);
    out.point.push(c.point);
    out.prob.push(None);
    out.epistemic_sd.push(None);
}
