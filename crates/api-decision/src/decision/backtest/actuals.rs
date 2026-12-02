//! A backtest's actuals: every input's `measure` and every `backtest.compare` measure, per
//! entity per `horizon.step` bucket of the window, read once through the [`SeriesReader`].
//!
//! **Missing** is the measure returning nothing (review focus 5), and is refused naming the
//! input or measure and the range:
//!
//! - nothing for the whole window;
//! - nothing at the window's start or end, for every entity: the window reaches past the
//!   data, so the run names the uncovered ranges rather than read them as zeros.
//!
//! Nothing for one entity over the whole window is not refused: the entity is skipped and
//! listed ([`Actuals::missing`], ruling B14, `super::churn`).
//!
//! Between the first and the last bucket any entity has, a bucket an entity has no row for
//! is a real 0 (ruling B5′: a count or sum measure reports no row for zero).

use crate::decision::inputs::SeriesQuery;
use std::collections::{BTreeMap, HashSet};

use chrono::NaiveDateTime;
use oxy_decision::spec::StepUnit;
use oxy_decision::{DecisionError, DecisionSpec};

use super::super::entities::qualify;
use super::super::inputs::SeriesReader;
use super::super::inputs::grid::Grid;
use super::super::inputs::params::refuse;

/// Per entity, one value per window bucket.
pub type PerEntity = BTreeMap<String, Vec<f64>>;

/// What a backtest read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Actuals {
    /// Per input, its actual path per entity: the engine's inputs.
    pub inputs: BTreeMap<String, PerEntity>,
    /// Per compared output, its actual total over the window per entity.
    pub compare: BTreeMap<String, BTreeMap<String, f64>>,
    /// Per entity some series returned nothing for over the whole window, the first such
    /// series and why: the backtest skips it (ruling B14).
    pub missing: BTreeMap<String, String>,
    /// Per `backtest.observed_actions` action, per entity, per bucket: what was actually
    /// done, where it was (`oxy_decision::observed`). Never refused, never a skip: a bucket
    /// with nothing recorded is the policy's.
    pub observed: oxy_decision::observed::ObservedActions,
    /// Per compared output with `backtest.observable`, per entity, per bucket: whether its
    /// actual is a real reading. The output's totals count only those buckets.
    pub observable: BTreeMap<String, BTreeMap<String, Vec<bool>>>,
}

impl Actuals {
    /// Keep only `entities`' paths and totals.
    pub fn retain(&mut self, entities: &[String]) {
        let entities: HashSet<&str> = entities.iter().map(String::as_str).collect();
        let kept = |e: &String| entities.contains(e.as_str());
        for paths in self.inputs.values_mut() {
            paths.retain(|e, _| kept(e));
        }
        for totals in self.compare.values_mut() {
            totals.retain(|e, _| kept(e));
        }
        self.missing.retain(|e, _| kept(e));
        for masks in self.observable.values_mut() {
            masks.retain(|e, _| kept(e));
        }
        for paths in self.observed.values_mut() {
            paths.retain(|e, _| kept(e));
        }
    }
}

/// One series to read: what it is called in a refusal, its measure and time dimension.
struct Series<'a> {
    what: String,
    measure: &'a str,
    time_dimension: String,
}

/// A bare `time_dimension` is a member of the measure's view.
fn qualified(measure: &str, time_dimension: &str) -> String {
    match measure.split_once('.') {
        Some((view, _)) => qualify(view, time_dimension),
        None => time_dimension.to_string(),
    }
}

fn text<'a>(spec: &'a DecisionSpec, input: &str, key: &str) -> Option<&'a str> {
    (spec.inputs.get(input))
        .and_then(|i| i.params.get(key))
        .and_then(|v| v.as_str())
}

/// Every series a backtest of `spec` reads: each input's (any `source`, a `custom` one
/// included, so each needs `measure` and `time_dimension`), then each compared output's.
fn series(spec: &DecisionSpec) -> Result<(Vec<Series<'_>>, Vec<(String, Series<'_>)>), String> {
    let mut inputs = Vec::new();
    for name in spec.inputs.keys() {
        let (Some(measure), Some(td)) = (
            text(spec, name, "measure"),
            text(spec, name, "time_dimension"),
        ) else {
            return Err(format!(
                "a backtest reads input `{name}`'s actuals from its `measure` and \
                 `time_dimension`; give it both"
            ));
        };
        inputs.push(Series {
            what: name.clone(),
            measure,
            time_dimension: qualified(measure, td),
        });
    }
    let backtest = (spec.backtest.as_ref()).ok_or(
        "a backtest needs the decision's `backtest:` block (`compare: { <output>: <measure> }`)",
    )?;
    let compare = (backtest.compare.iter())
        .map(|(output, measure)| {
            let s = Series {
                what: format!("backtest.compare.{output}"),
                measure,
                time_dimension: qualified(measure, &backtest.time_dimension),
            };
            (output.clone(), s)
        })
        .collect();
    Ok((inputs, compare))
}

/// What a start can check without reading anything: every series a backtest needs is named.
pub fn named(spec: &DecisionSpec) -> Result<(), String> {
    series(spec).map(|_| ())
}

/// Read every input's and every compared output's actuals over `grid`.
pub async fn read(
    reader: &dyn SeriesReader,
    spec: &DecisionSpec,
    entities: &[String],
    grid: &Grid,
) -> Result<Actuals, DecisionError> {
    let (inputs, compare) = series(spec).map_err(|e| refuse("", "", e))?;
    let mut out = Actuals::default();
    for s in &inputs {
        let (paths, missing) = one(reader, &spec.entities.key, s, entities, grid).await?;
        out.inputs.insert(s.what.clone(), paths);
        note_missing(&mut out.missing, missing);
    }
    let backtest = spec.backtest.as_ref().expect("series() checked the block");
    let replay = Replay {
        reader,
        key: &spec.entities.key,
        backtest,
        entities,
        grid,
    };
    for (output, s) in &compare {
        let (paths, missing) = one(reader, &spec.entities.key, s, entities, grid).await?;
        note_missing(&mut out.missing, missing);
        let mask = match backtest.observable.get(output) {
            Some(m) => Some(observable(&replay, output, m).await?),
            None => None,
        };
        let totals = (paths.into_iter())
            .map(|(e, v)| {
                let seen = mask.as_ref().and_then(|m| m.get(&e));
                let total = (v.iter().enumerate())
                    .filter(|(t, _)| mask.is_none() || seen.is_some_and(|m| m[*t]))
                    .map(|(_, x)| x)
                    .sum();
                (e, total)
            })
            .collect();
        out.compare.insert(output.clone(), totals);
        if let Some(m) = mask {
            out.observable.insert(output.clone(), m);
        }
    }
    for (action, o) in &backtest.observed_actions {
        let path = observed(&replay, action, o).await?;
        out.observed.insert(action.clone(), path);
    }
    Ok(out)
}

/// What every read of one backtest's actuals shares.
#[derive(Clone, Copy)]
struct Replay<'a> {
    reader: &'a dyn SeriesReader,
    /// The entity key (`entities.key`).
    key: &'a str,
    backtest: &'a oxy_decision::spec::BacktestSpec,
    entities: &'a [String],
    grid: &'a Grid,
}

/// Per entity per bucket, whether `output`'s actual is a real reading: `measure` above 0.
/// An entity the measure has no row for is never observable; a measure missing for every
/// entity over the window, or at its start or end, is refused as a compared one is.
async fn observable(
    replay: &Replay<'_>,
    output: &str,
    measure: &str,
) -> Result<BTreeMap<String, Vec<bool>>, DecisionError> {
    let Replay {
        reader,
        key,
        backtest,
        entities,
        grid,
    } = *replay;
    let td = qualified(measure, &backtest.time_dimension);
    let rows = reader
        .series(SeriesQuery {
            measure,
            time_dimension: &td,
            entity_key: key,
            granularity: grid.unit,
            period: grid.period(),
            filter: None,
        })
        .await
        .map_err(|e| {
            refuse(
                &format!("backtest.observable.{output}"),
                "",
                format!("reading `{measure}`: {e}"),
            )
        })?;
    let aligned: BTreeMap<String, Vec<Option<f64>>> =
        rows.into_iter().map(|(k, r)| (k, grid.align(&r))).collect();
    // Missing for every entity is a gap in the data, not "not observable" (module docs);
    // no row for one entity is that entity never observable.
    let at = format!("backtest.observable.{output}");
    spans_window(&at, measure, grid, aligned.values())?;
    Ok((entities.iter())
        .map(|e| {
            let mask = match aligned.get(e) {
                Some(v) => v.iter().map(|x| x.is_some_and(|x| x > 0.0)).collect(),
                None => vec![false; grid.len],
            };
            (e.clone(), mask)
        })
        .collect())
}

/// One observed action's recorded value per entity per bucket, `Some` where `when` is above
/// 0 (or, with no `when`, where the measure has a row).
async fn observed(
    replay: &Replay<'_>,
    action: &str,
    o: &oxy_decision::spec::ObservedActionSpec,
) -> Result<BTreeMap<String, Vec<Option<f64>>>, DecisionError> {
    let Replay {
        reader,
        key,
        backtest,
        entities,
        grid,
    } = *replay;
    let at = format!("backtest.observed_actions.{action}");
    let read = |measure: &str| {
        let td = qualified(measure, &backtest.time_dimension);
        let at = at.clone();
        let measure = measure.to_string();
        async move {
            let rows = reader
                .series(SeriesQuery {
                    measure: &measure,
                    time_dimension: &td,
                    entity_key: key,
                    granularity: grid.unit,
                    period: grid.period(),
                    filter: None,
                })
                .await
                .map_err(|e| refuse(&at, "", format!("reading `{measure}`: {e}")))?;
            Ok::<_, DecisionError>(
                (rows.into_iter())
                    .map(|(k, r)| (k, grid.align(&r)))
                    .collect::<BTreeMap<_, _>>(),
            )
        }
    };
    let values = read(&o.measure).await?;
    let when = match &o.when {
        Some(w) => Some(read(w).await?),
        None => None,
    };
    let mut out = BTreeMap::new();
    for e in entities {
        let Some(v) = values.get(e) else { continue };
        let path = (0..grid.len)
            .map(|t| {
                let on = match &when {
                    Some(w) => w.get(e).and_then(|p| p[t]).is_some_and(|x| x > 0.0),
                    None => true,
                };
                if on { v[t] } else { None }
            })
            .collect();
        out.insert(e.clone(), path);
    }
    Ok(out)
}

/// The first series missing for an entity is the one named.
fn note_missing(all: &mut BTreeMap<String, String>, missing: BTreeMap<String, String>) {
    for (e, why) in missing {
        all.entry(e).or_insert(why);
    }
}

/// One series' paths, and per entity it returned nothing for, why.
type Read = (PerEntity, BTreeMap<String, String>);

async fn one(
    reader: &dyn SeriesReader,
    key: &str,
    s: &Series<'_>,
    entities: &[String],
    grid: &Grid,
) -> Result<Read, DecisionError> {
    let rows = reader
        .series(SeriesQuery {
            measure: s.measure,
            time_dimension: &s.time_dimension,
            entity_key: key,
            granularity: grid.unit,
            period: grid.period(),
            filter: None,
        })
        .await
        .map_err(|e| refuse(&s.what, "", format!("reading `{}`: {e}", s.measure)))?;
    covered(s, grid, &rows, entities)
}

/// The buckets `[from, to)` of `grid`, named by the first and last bucket.
pub fn range(grid: &Grid, from: usize, to: usize) -> String {
    let show = |t: NaiveDateTime| match grid.unit {
        StepUnit::Hour => t.format("%Y-%m-%d %H:00").to_string(),
        _ => t.format("%Y-%m-%d").to_string(),
    };
    match to.saturating_sub(from) {
        0 | 1 => show(grid.at(from)),
        _ => format!("{} to {}", show(grid.at(from)), show(grid.at(to - 1))),
    }
}

/// Refuse `what` where `measure`'s rows (`aligned`, per entity on the grid) are missing for
/// every entity: over the whole window, or at its start or end (module docs).
fn spans_window<'v>(
    what: &str,
    measure: &str,
    grid: &Grid,
    aligned: impl Iterator<Item = &'v Vec<Option<f64>>> + Clone,
) -> Result<(), DecisionError> {
    let present = |i: usize| aligned.clone().any(|v| v[i].is_some());
    let whole = range(grid, 0, grid.len);
    let Some(first) = (0..grid.len).find(|&i| present(i)) else {
        let why = format!("no actuals for the window {whole}: `{measure}` returned nothing");
        return Err(refuse(what, "", why));
    };
    let last = (0..grid.len).rev().find(|&i| present(i)).unwrap_or(first);
    let mut gaps = Vec::new();
    if first > 0 {
        gaps.push(range(grid, 0, first));
    }
    if last + 1 < grid.len {
        gaps.push(range(grid, last + 1, grid.len));
    }
    if gaps.is_empty() {
        return Ok(());
    }
    let why = format!(
        "no actuals for {} of the window {whole}: `{measure}` returned nothing there",
        gaps.join(" and ")
    );
    Err(refuse(what, "", why))
}

/// `rows` on the grid, per entity, refused where they are missing for every entity, and
/// the entities they are missing for over the whole window set aside (module docs).
fn covered(
    s: &Series<'_>,
    grid: &Grid,
    rows: &BTreeMap<String, Vec<(NaiveDateTime, f64)>>,
    entities: &[String],
) -> Result<Read, DecisionError> {
    let aligned: BTreeMap<&String, Vec<Option<f64>>> =
        rows.iter().map(|(k, r)| (k, grid.align(r))).collect();
    spans_window(&s.what, s.measure, grid, aligned.values())?;
    let whole = range(grid, 0, grid.len);
    let measure = s.measure;
    let (mut paths, mut missing) = (PerEntity::new(), BTreeMap::new());
    for e in entities {
        match aligned.get(e) {
            Some(v) if v.iter().any(Option::is_some) => {
                paths.insert(e.clone(), v.iter().map(|x| x.unwrap_or(0.0)).collect());
            }
            _ => {
                let why = format!(
                    "`{}`: `{measure}` returned nothing for it over the window {whole}",
                    s.what
                );
                missing.insert(e.clone(), why);
            }
        }
    }
    Ok((paths, missing))
}
