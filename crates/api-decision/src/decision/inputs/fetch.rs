//! Every read a run's platform inputs need, done once before anything is fitted.

use crate::decision::inputs::SeriesQuery;
use std::collections::BTreeMap;

use chrono::{NaiveDateTime, Utc};
use oxy_decision::spec::{InputSourceKind, StepUnit};
use oxy_decision::{DecisionError, DecisionSpec};

use super::grid::Grid;
use super::params::{self, Params, refuse};
use super::{InputAsOf, SeriesReader};

/// Per series key, values on a grid (`None` where the bucket was not returned).
pub type Aligned = BTreeMap<String, Vec<Option<f64>>>;

/// Where a `forecast` input's future (its point over the horizon) is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FutureFrom {
    /// Its `measure` over the horizon: a run of today, whose horizon has not happened.
    Measure,
    /// Its `error_measure` (the past forecasts) over the horizon: a backtest's view as of
    /// the window's start, whose `measure` there is the realized actual (ruling B10).
    PastForecasts,
}

/// What one input read.
pub struct Fetched {
    pub params: Params,
    /// The join group's history grid, for an input that draws dates.
    pub grid: Option<Grid>,
    /// `measure` over the history grid (keyed by the `group_by` value for a pooled
    /// empirical input).
    pub history: Aligned,
    /// Per key, the steps `fit_only_when` held.
    pub mask: Option<BTreeMap<String, Vec<bool>>>,
    /// A forecast's `error_measure` (its past forecasts) over the history grid.
    pub past_forecast: Aligned,
    /// A forecast's `measure` over the horizon.
    pub future: Aligned,
    /// A pooled empirical input's `group_by` value per entity.
    pub pool: BTreeMap<String, String>,
    /// Per `regressors` entry, its values over the history grid and over the horizon.
    pub regressors: Vec<(Aligned, Aligned)>,
    pub as_of: InputAsOf,
}

/// The platform inputs' params, by name; `custom` inputs are left out.
pub fn platform(spec: &DecisionSpec) -> Result<BTreeMap<String, Params>, DecisionError> {
    (spec.inputs.iter())
        .filter(|(_, i)| i.source != InputSourceKind::Custom)
        .map(|(name, i)| Ok((name.clone(), Params::read(name, i)?)))
        .collect()
}

/// Per join group, its history length: the longest lookback of the inputs that draw dates.
pub fn group_lookbacks(
    inputs: &BTreeMap<String, Params>,
    unit: StepUnit,
    horizon: usize,
) -> BTreeMap<String, usize> {
    let mut lookbacks: BTreeMap<String, usize> = BTreeMap::new();
    for p in inputs.values().filter(|p| p.draws_dates()) {
        let n = params::lookback(p, unit, horizon);
        let at = lookbacks.entry(p.time_dimension.clone()).or_default();
        *at = (*at).max(n);
    }
    lookbacks
}

/// One history grid per join group ([`group_lookbacks`] long).
pub fn group_grids(
    inputs: &BTreeMap<String, Params>,
    unit: StepUnit,
    horizon: usize,
    as_of: NaiveDateTime,
) -> BTreeMap<String, Grid> {
    (group_lookbacks(inputs, unit, horizon).into_iter())
        .map(|(group, n)| (group, Grid::history(unit, as_of, n)))
        .collect()
}

/// One input's reads.
struct Reads<'a> {
    name: &'a str,
    p: &'a Params,
    key: &'a str,
    reader: &'a dyn SeriesReader,
    latest: Option<NaiveDateTime>,
}

impl Reads<'_> {
    /// The measure's history over `grid`, the `fit_only_when` mask, and the past forecasts
    /// (`error_measure`), each read only when the input names it.
    async fn history(
        &mut self,
        grid: &Grid,
    ) -> Result<(Aligned, Option<BTreeMap<String, Vec<bool>>>, Aligned), DecisionError> {
        let p = self.p;
        let history = self.read(&p.measure, grid, None).await?;
        let mask = match &p.fit_only_when {
            Some(f) => Some(presence(&self.read(&p.measure, grid, Some(f)).await?)),
            None => None,
        };
        let past_forecast = match &p.error_measure {
            Some(m) => self.read(m, grid, None).await?,
            None => Aligned::new(),
        };
        Ok((history, mask, past_forecast))
    }

    /// A `forecast` input's future over `horizon`: its measure, or its past forecasts.
    async fn future(&mut self, from: FutureFrom, horizon: &Grid) -> Result<Aligned, DecisionError> {
        let p = self.p;
        let measure = match (from, &p.error_measure) {
            (FutureFrom::Measure, _) => &p.measure,
            (FutureFrom::PastForecasts, Some(m)) => m,
            (FutureFrom::PastForecasts, None) => {
                return Err(refuse(
                    self.name,
                    "",
                    "no past forecasts (`error_measure`) to view",
                ));
            }
        };
        self.read(measure, horizon, None).await
    }

    /// Each regressor over the history `grid` and ahead over `horizon`.
    async fn regressors(
        &mut self,
        grid: &Grid,
        horizon: &Grid,
    ) -> Result<Vec<(Aligned, Aligned)>, DecisionError> {
        let mut out = Vec::with_capacity(self.p.regressors.len());
        for reg in &self.p.regressors {
            let past = self
                .read_on(&reg.measure, &reg.time_dimension, grid)
                .await?;
            let ahead = self
                .read_on(&reg.measure, &reg.time_dimension, horizon)
                .await?;
            out.push((past, ahead));
        }
        Ok(out)
    }

    /// `measure` on its own `time_dimension` (a regressor's view), over `grid`.
    async fn read_on(
        &self,
        measure: &str,
        time_dimension: &str,
        grid: &Grid,
    ) -> Result<Aligned, DecisionError> {
        let rows = (self.reader)
            .series(SeriesQuery {
                measure,
                time_dimension,
                entity_key: self.key,
                granularity: grid.unit,
                period: grid.period(),
                filter: None,
            })
            .await
            .map_err(|e| refuse(self.name, "", format!("reading regressor `{measure}`: {e}")))?;
        Ok((rows.iter())
            .map(|(k, r)| (k.clone(), grid.align(r)))
            .collect())
    }

    async fn read(
        &mut self,
        measure: &str,
        grid: &Grid,
        filter: Option<&str>,
    ) -> Result<Aligned, DecisionError> {
        let p = self.p;
        let rows = (self.reader)
            .series(SeriesQuery {
                measure,
                time_dimension: &p.time_dimension,
                entity_key: self.key,
                granularity: grid.unit,
                period: grid.period(),
                filter,
            })
            .await
            .map_err(|e| refuse(self.name, "", format!("reading `{measure}`: {e}")))?;
        if filter.is_none() {
            let latest = rows.values().filter_map(|r| grid.latest(r)).max();
            self.latest = self.latest.max(latest);
        }
        Ok((rows.iter())
            .map(|(k, r)| (k.clone(), grid.align(r)))
            .collect())
    }
}

/// Everything one input reads, over its group's `grid` and the horizon from `as_of`.
pub async fn input(
    spec: &DecisionSpec,
    (name, p): (&str, &Params),
    grid: Option<Grid>,
    reader: &dyn SeriesReader,
    (as_of, from): (NaiveDateTime, FutureFrom),
) -> Result<Fetched, DecisionError> {
    let queried_at = Utc::now();
    let pooled = (p.kind == InputSourceKind::Empirical)
        .then_some(p.group_by.as_deref())
        .flatten();
    let key = pooled.unwrap_or(&spec.entities.key);
    let mut r = Reads {
        name,
        p,
        key,
        reader,
        latest: None,
    };
    let horizon = Grid::future(spec.horizon.step, as_of, spec.horizon.length);
    let (history, mask, past_forecast) = match &grid {
        Some(grid) => r.history(grid).await?,
        None => Default::default(),
    };
    let future = match p.kind == InputSourceKind::Forecast {
        true => r.future(from, &horizon).await?,
        false => Aligned::new(),
    };
    let regressors = match &grid {
        Some(grid) => r.regressors(grid, &horizon).await?,
        None => Vec::new(),
    };
    let pool = match pooled {
        Some(g) => (reader.attribute(&p.measure, &spec.entities.key, g).await)
            .map_err(|e| refuse(name, "", format!("reading `group_by` `{g}`: {e}")))?,
        None => BTreeMap::new(),
    };
    let latest_bucket = r.latest;
    Ok(Fetched {
        params: p.clone(),
        grid,
        history,
        mask,
        past_forecast,
        future,
        pool,
        regressors,
        as_of: InputAsOf {
            queried_at,
            latest_bucket,
        },
    })
}

/// Per key, the steps a filtered read returned a bucket for.
fn presence(kept: &Aligned) -> BTreeMap<String, Vec<bool>> {
    (kept.iter())
        .map(|(k, v)| (k.clone(), v.iter().map(Option::is_some).collect()))
        .collect()
}

/// Every platform input's reads, in name order.
pub async fn all(
    spec: &DecisionSpec,
    reader: &dyn SeriesReader,
    (as_of, from): (NaiveDateTime, FutureFrom),
) -> Result<BTreeMap<String, Fetched>, DecisionError> {
    let inputs = platform(spec)?;
    let grids = group_grids(&inputs, spec.horizon.step, spec.horizon.length, as_of);
    let mut out = BTreeMap::new();
    for (name, p) in &inputs {
        let grid = (p.draws_dates())
            .then(|| grids.get(&p.time_dimension).copied())
            .flatten();
        out.insert(
            name.clone(),
            input(spec, (name, p), grid, reader, (as_of, from)).await?,
        );
    }
    Ok(out)
}
