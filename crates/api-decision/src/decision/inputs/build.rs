//! Platform inputs from fetched series to the pure sources `oxy_decision` samples.
//!
//! Inputs whose history shares a `time_dimension` form one join group (R-b2): one grid, one
//! `observable` mask, one block length, so every input and entity of the group indexes its
//! history with the same date draw. A bucket with no row inside the fetched window is a
//! real 0 (nothing sold, nothing due), not a gap, for every input kind (ruling B5′); only
//! an entity with no row at all is refused. By default (`censored: group`) a step is
//! observable unless `fit_only_when` masked it for some entity of some input in the group.
//! An input with `censored: per_entity_nearest` leaves a step out only where it masked every
//! entity: a step masked for one entity (its stockout) stays in the draw for the rest, and
//! that entity's source reads its nearest observed day instead.

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::NaiveDateTime;
use oxy_decision::inputs::sources::{
    Dates, EmpiricalSource, ErrorModel, ForecastSource, ProjectionSource,
};
use oxy_decision::spec::{InputSourceKind, StepUnit};
use oxy_decision::{DecisionError, DecisionSpec};

use super::fetch::{self, Aligned, Fetched, FutureFrom};
use super::grid::Grid;
use super::params::{Censored, default_block, floor_steps, refuse};
use super::regress::EntityX;
use super::view;
use super::{Built, BuiltSource, InputNote, InputNotes, InputsAsOf, SeriesReader, Shared, fit};

/// Read every platform input's series, then fit and build its source (on a blocking
/// thread: a projection fits once per entity). `custom` inputs are not built here.
pub async fn sources(
    spec: &DecisionSpec,
    entities: &[String],
    reader: &dyn SeriesReader,
    as_of: NaiveDateTime,
) -> Result<Built, DecisionError> {
    sources_with(spec, entities, reader, (as_of, FutureFrom::Measure)).await
}

/// [`sources`], with a `forecast` input's future read from `from` (a backtest's view reads
/// the past forecasts, ruling B10).
pub async fn sources_with(
    spec: &DecisionSpec,
    entities: &[String],
    reader: &dyn SeriesReader,
    at: (NaiveDateTime, FutureFrom),
) -> Result<Built, DecisionError> {
    let fetched = fetch::all(spec, reader, at).await?;
    let (spec, entities) = (spec.clone(), entities.to_vec());
    tokio::task::spawn_blocking(move || assemble(&spec, &entities, fetched))
        .await
        .map_err(|e| refuse("", "", format!("fitting the inputs panicked: {e}")))?
}

/// A run's platform inputs, read as of its first claim (`started_at`), so a resume reads
/// the same window. A run with only `custom` inputs reads nothing.
pub async fn for_run(
    reader: &dyn SeriesReader,
    spec: &DecisionSpec,
    entities: &[String],
    started_at: chrono::DateTime<chrono::Utc>,
) -> Result<Built, DecisionError> {
    if (spec.inputs.values()).all(|i| i.source == InputSourceKind::Custom) {
        return Ok(Default::default());
    }
    sources(spec, entities, reader, started_at.naive_utc()).await
}

/// A date-drawing input before its group's `observable` is known.
struct Member {
    name: String,
    /// The series the source indexes with drawn dates, by key.
    pool: Aligned,
    block: usize,
    kind: Pending,
    censored: Censored,
    /// The cycle draws keep in phase with: the hour of day on an hourly grid, else none.
    period: usize,
    /// A projection's regressors' fitted effects, the mean over its entities.
    effects: BTreeMap<String, f64>,
}

enum Pending {
    Projection {
        point: BTreeMap<String, Vec<f64>>,
        floor: Option<f64>,
    },
    Empirical {
        pool_of: BTreeMap<String, String>,
    },
    Forecast {
        point: BTreeMap<String, Vec<f64>>,
    },
}

/// Fetched series to sources, notes and as-of times.
pub fn assemble(
    spec: &DecisionSpec,
    entities: &[String],
    fetched: BTreeMap<String, Fetched>,
) -> Result<Built, DecisionError> {
    let mut out: BTreeMap<String, BuiltSource> = BTreeMap::new();
    let mut notes = InputNotes::default();
    let mut as_of = InputsAsOf::default();
    let mut groups: BTreeMap<String, Vec<Member>> = BTreeMap::new();
    let mut points = view::Points::new();
    for (name, f) in fetched {
        as_of.0.insert(name.clone(), f.as_of.clone());
        notes.inputs.insert(name.clone(), note(&f));
        match member(spec, entities, &name, &f)? {
            Some(m) => {
                if let Pending::Projection { point, .. } | Pending::Forecast { point } = &m.kind {
                    points.insert(name.clone(), point.clone());
                }
                let group = f.params.time_dimension.clone();
                groups.entry(group).or_default().push(m);
            }
            None => {
                let point = future_points(&name, entities, &f.future)?;
                points.insert(name.clone(), point.clone());
                let relative = f.params.spread.unwrap_or(0.0);
                let errors = ErrorModel::DeclaredSpread { relative };
                let source = Arc::new(ForecastSource::new(point, errors, spec.seed));
                notes.count(&name, source.clone());
                out.insert(name, Box::new(Shared(source)));
            }
        }
    }
    for (group, members) in groups {
        build_group(spec.seed, &group, members, &mut out, &mut notes)?;
    }
    let forecast = view::frozen(spec, entities, &points, &out)?;
    Ok((out, notes, as_of, forecast))
}

fn note(f: &Fetched) -> InputNote {
    let p = &f.params;
    let kind = p.kind;
    InputNote {
        source: format!("{kind:?}").to_lowercase(),
        group: p.draws_dates().then(|| p.time_dimension.clone()),
        independent: !p.draws_dates(),
        fitted_without_censoring: matches!(
            kind,
            InputSourceKind::Projection | InputSourceKind::Empirical
        ) && p.fit_only_when.is_none(),
        declared_spread: kind == InputSourceKind::Forecast && !p.draws_dates(),
        ..Default::default()
    }
}

/// `key`'s regressors (zero-filled: a bucket with no row is a 0, ruling B5′), or `None`
/// for an input without them.
fn regressors_of(f: &Fetched, key: &str, len: usize, horizon: usize) -> Option<EntityX> {
    if f.regressors.is_empty() {
        return None;
    }
    let filled = |a: &Aligned, n: usize| -> Vec<f64> {
        let v = a.get(key).map(Vec::as_slice).unwrap_or_default();
        (0..n)
            .map(|i| v.get(i).copied().flatten().unwrap_or(0.0))
            .collect()
    };
    let (history, future) = (f.regressors.iter())
        .map(|(past, ahead)| (filled(past, len), filled(ahead, horizon)))
        .unzip();
    Some(EntityX { history, future })
}

/// `true` at the steps `f`'s `fit_only_when` held for `key` (every step without one).
fn mask_for(f: &Fetched, key: &str, len: usize) -> Vec<bool> {
    match &f.mask {
        None => vec![true; len],
        Some(m) => m.get(key).cloned().unwrap_or_else(|| vec![false; len]),
    }
}

/// `key`'s series with each bucket it has no row for read as 0 (ruling B5′), refused when
/// the measure returned nothing for it at all.
fn rows(f: &Aligned, (input, entity): (&str, &str), key: &str) -> Result<Vec<f64>, DecisionError> {
    match f.get(key) {
        Some(v) if v.iter().any(Option::is_some) => {
            Ok(v.iter().map(|x| x.unwrap_or(0.0)).collect())
        }
        _ => {
            // The reason is stored for every caller who may see the run; the key (the
            // entity, or its `group_by` pool) is logged only (DE-25).
            tracing::warn!(
                input,
                entity,
                key,
                "decision input: the measure returned no rows"
            );
            Err(refuse(
                input,
                entity,
                "the measure returned no rows for one of the run's entities",
            ))
        }
    }
}

/// The group member `f` becomes, or `None` for a forecast with a declared spread.
/// `key`'s history (zero-filled as [`rows`]), refused when its first row leaves fewer
/// steps to the window's end than the fit floor (review I1): the buckets before an
/// entity's first row are not history it has, so they never pass for its zeros.
fn history(
    f: &Fetched,
    grid: &Grid,
    (input, entity): (&str, &str),
    key: &str,
) -> Result<Vec<f64>, DecisionError> {
    let values = rows(&f.history, (input, entity), key)?;
    let first = (f.history.get(key))
        .and_then(|v| v.iter().position(Option::is_some))
        .unwrap_or(0);
    let (span, floor) = (grid.len - first, floor_steps(f.params.kind, grid.unit));
    if span < floor {
        return Err(fit::under_floor(input, entity, span, floor));
    }
    Ok(values)
}

fn member(
    spec: &DecisionSpec,
    entities: &[String],
    name: &str,
    f: &Fetched,
) -> Result<Option<Member>, DecisionError> {
    let Some(grid) = f.grid else {
        return Ok(None);
    };
    let unit_block = default_block(grid.unit);
    let mut mean_effects = BTreeMap::new();
    let (pool, block, kind) = match f.params.kind {
        InputSourceKind::Projection => {
            let (mut pool, mut point, mut season) = (Aligned::new(), BTreeMap::new(), 1);
            let mut effects: Vec<Vec<f64>> = vec![vec![]; f.params.regressors.len()];
            for e in entities {
                let history = history(f, &grid, (name, e), e)?;
                let mask = f.mask.as_ref().map(|_| mask_for(f, e, grid.len));
                let x = regressors_of(f, e, grid.len, spec.horizon.length);
                let fitted = fit::entity(
                    (name, e),
                    &grid,
                    &history,
                    mask.as_deref(),
                    (spec.horizon.length, x.as_ref()),
                )?;
                for (k, effect) in fitted.effects.iter().enumerate() {
                    effects[k].push(*effect);
                }
                season = season.max(fitted.season);
                pool.insert(e.clone(), fitted.residuals);
                point.insert(e.clone(), fitted.point);
            }
            let floor = f.params.floor;
            mean_effects = (f.params.regressors.iter().zip(&effects))
                .map(|(r, e)| {
                    (
                        r.measure.clone(),
                        e.iter().sum::<f64>() / e.len().max(1) as f64,
                    )
                })
                .collect();
            (pool, season, Pending::Projection { point, floor })
        }
        InputSourceKind::Empirical => empirical(name, entities, f, &grid, unit_block)?,
        _ => forecast_errors(name, entities, f, &grid, unit_block)?,
    };
    Ok(Some(Member {
        name: name.to_string(),
        pool,
        block,
        kind,
        censored: f.params.censored,
        effects: mean_effects,
        period: match grid.unit {
            StepUnit::Hour => 24,
            _ => 1,
        },
    }))
}

fn empirical(
    name: &str,
    entities: &[String],
    f: &Fetched,
    grid: &Grid,
    block: usize,
) -> Result<(Aligned, usize, Pending), DecisionError> {
    let pooled = f.params.group_by.is_some();
    let mut keys = Aligned::new();
    for e in entities {
        let key = match pooled {
            true => f
                .pool
                .get(e)
                .ok_or_else(|| refuse(name, e, "the entity has no `group_by` value to pool by"))?,
            false => e,
        };
        if !keys.contains_key(key) {
            let values = history(f, grid, (name, e), key)?;
            let masked = (values.into_iter().zip(mask_for(f, key, grid.len)))
                .map(|(v, keep)| keep.then_some(v))
                .collect();
            keys.insert(key.clone(), masked);
        }
    }
    let pool = keys;
    let pool_of = match pooled {
        true => f.pool.clone(),
        false => BTreeMap::new(),
    };
    Ok((pool, block, Pending::Empirical { pool_of }))
}

/// A forecast's learned error: `actual − past forecast` per unmasked date (R-b5).
fn forecast_errors(
    name: &str,
    entities: &[String],
    f: &Fetched,
    grid: &Grid,
    block: usize,
) -> Result<(Aligned, usize, Pending), DecisionError> {
    let (mut pool, len) = (Aligned::new(), grid.len);
    for e in entities {
        let actual = history(f, grid, (name, e), e)?;
        let past = rows(&f.past_forecast, (name, e), e)?;
        let mask = mask_for(f, e, len);
        let err = (0..len)
            .map(|i| mask[i].then(|| actual[i] - past[i]))
            .collect();
        pool.insert(e.clone(), err);
    }
    let point = future_points(name, entities, &f.future)?;
    Ok((pool, block, Pending::Forecast { point }))
}

/// A forecast's future per entity; a bucket it did not return is 0 (nothing due then),
/// an entity it returned nothing for is refused.
fn future_points(
    name: &str,
    entities: &[String],
    future: &Aligned,
) -> Result<BTreeMap<String, Vec<f64>>, DecisionError> {
    (entities.iter())
        .map(|e| Ok((e.clone(), rows(future, (name, e), e)?)))
        .collect()
}

/// The steps every member keeps in the draw, and the history length (ruling B5′: only
/// `fit_only_when` leaves a `None`). A `censored: group` member keeps a step only where every
/// entity has a value; a `per_entity_nearest` member wherever some entity has one, and an
/// entity masked there reads its nearest observed day (`oxy_decision`'s sources).
fn observable(members: &[Member]) -> (usize, Vec<bool>) {
    let len = (members.iter())
        .flat_map(|m| m.pool.values().map(Vec::len))
        .max()
        .unwrap_or(0);
    let has = |v: &Vec<Option<f64>>, i: usize| v.get(i).is_some_and(Option::is_some);
    let at = |i: usize| {
        (members.iter()).all(|m| match m.censored {
            Censored::Group => m.pool.values().all(|v| has(v, i)),
            Censored::PerEntityNearest => m.pool.values().any(|v| has(v, i)),
        })
    };
    (len, (0..len).map(at).collect())
}

/// The group's shared mask and block, then each member's source.
fn build_group(
    seed: u64,
    group: &str,
    members: Vec<Member>,
    out: &mut BTreeMap<String, BuiltSource>,
    notes: &mut InputNotes,
) -> Result<(), DecisionError> {
    let (len, observable) = observable(&members);
    let kept = observable.iter().filter(|o| **o).count();
    if kept == 0 {
        let names: Vec<&str> = members.iter().map(|m| m.name.as_str()).collect();
        return Err(refuse(
            &names.join(", "),
            "",
            format!(
                "`fit_only_when` masks every step of the `{group}` history for some input \
                 (each `censored` rule applied); nothing to resample"
            ),
        ));
    }
    let shared = Draw {
        group: group.to_string(),
        observable,
        block: members.iter().map(|m| m.block).max().unwrap_or(1),
        period: members.iter().map(|m| m.period).max().unwrap_or(1),
        seed,
    };
    let alone = members.len() == 1;
    for m in members {
        if let Some(n) = notes.inputs.get_mut(&m.name) {
            n.independent = alone;
            n.history_steps = Some(len);
            n.regressors = m.effects.clone();
            n.observable_steps = Some(kept);
        }
        let source = shared.source(&m.name, m.kind, m.pool, notes);
        out.insert(m.name, source);
    }
    Ok(())
}

/// What every source of one join group draws its dates with.
struct Draw {
    group: String,
    observable: Vec<bool>,
    block: usize,
    period: usize,
    seed: u64,
}

impl Draw {
    /// The member's source, its negative-draw counter handed to `notes`.
    fn source(
        &self,
        name: &str,
        kind: Pending,
        pool: Aligned,
        notes: &mut InputNotes,
    ) -> BuiltSource {
        let (g, obs, block, seed) = (
            self.group.clone(),
            self.observable.clone(),
            self.block,
            self.seed,
        );
        match kind {
            Pending::Projection { point, floor } => {
                let s = Arc::new(
                    ProjectionSource::new(
                        g,
                        point,
                        pool,
                        Dates {
                            observable: obs,
                            block,
                            seed,
                        },
                        floor,
                    )
                    .with_period(self.period),
                );
                notes.count(name, s.clone());
                Box::new(Shared(s))
            }
            Pending::Empirical { pool_of } => {
                let s = Arc::new(
                    EmpiricalSource::new(
                        g,
                        pool,
                        pool_of,
                        Dates {
                            observable: obs,
                            block,
                            seed,
                        },
                    )
                    .with_period(self.period),
                );
                notes.count(name, s.clone());
                Box::new(Shared(s))
            }
            Pending::Forecast { point } => {
                let errors = ErrorModel::Residuals {
                    pool,
                    observable: obs,
                    block,
                    group: g,
                };
                let s = Arc::new(ForecastSource::new(point, errors, seed).with_period(self.period));
                notes.count(name, s.clone());
                Box::new(Shared(s))
            }
        }
    }
}
