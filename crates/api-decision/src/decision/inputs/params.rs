//! A platform input's keys, read out of `InputSpec.params` **[format]** (`lookback`,
//! `fit_only_when`, `censored`, `group_by`, `floor`, `error_measure`, `spread` may be renamed).

use oxy_decision::spec::{InputSourceKind, InputSpec, StepUnit};
use oxy_decision::{DecisionError, InputError};

/// How `fit_only_when` censors the input's join group (`censored:`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Censored {
    /// A step masked for any entity leaves the draw for every entity (the default).
    #[default]
    Group,
    /// A step masked for an entity leaves the draw for that entity only: where the shared
    /// draw lands on it, the entity reads its nearest observed step of the same phase.
    PerEntityNearest,
}

impl Censored {
    fn read(name: &str, spec: &InputSpec, fit_only_when: bool) -> Result<Self, DecisionError> {
        let Some(v) = spec.params.get("censored") else {
            return Ok(Self::Group);
        };
        let rule = match v.as_str() {
            Some("group") => Self::Group,
            Some("per_entity_nearest") => Self::PerEntityNearest,
            _ => {
                return Err(refuse(
                    name,
                    "",
                    "`censored` must be `group` or `per_entity_nearest`",
                ));
            }
        };
        if !fit_only_when {
            return Err(refuse(name, "", "`censored` needs `fit_only_when`"));
        }
        Ok(rule)
    }
}

/// A series a `projection` is regressed on (`regressors:`), read per entity over the
/// history and the horizon on `time_dimension` ([`super::regress`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Regressor {
    pub measure: String,
    pub time_dimension: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Params {
    pub kind: InputSourceKind,
    pub measure: String,
    pub time_dimension: String,
    pub fit_only_when: Option<String>,
    pub censored: Censored,
    pub lookback: Option<usize>,
    pub floor: Option<f64>,
    pub group_by: Option<String>,
    pub error_measure: Option<String>,
    pub spread: Option<f64>,
    pub regressors: Vec<Regressor>,
}

/// `regressors: [{ measure, time_dimension? }]` (or bare measure names), on a `projection`
/// only. A regressor's `time_dimension` defaults to the input's own, on the regressor's view.
fn regressors(
    name: &str,
    spec: &InputSpec,
    time_dimension: &str,
) -> Result<Vec<Regressor>, DecisionError> {
    let Some(v) = spec.params.get("regressors") else {
        return Ok(vec![]);
    };
    if spec.source != InputSourceKind::Projection {
        return Err(refuse(
            name,
            "",
            "`regressors` are for a `projection` input only",
        ));
    }
    let bad = || {
        refuse(
            name,
            "",
            "`regressors` is a list of `{ measure, time_dimension? }` (or measure names)",
        )
    };
    let bare = time_dimension.rsplit('.').next().unwrap_or(time_dimension);
    let list = v.as_sequence().ok_or_else(bad)?;
    list.iter()
        .map(|r| {
            let measure = (r.as_str())
                .or_else(|| r.get("measure").and_then(|m| m.as_str()))
                .ok_or_else(bad)?;
            let view = measure.split_once('.').map_or("", |(v, _)| v);
            let td = (r.get("time_dimension").and_then(|t| t.as_str()))
                .map_or_else(|| format!("{view}.{bare}"), str::to_string);
            let td = match (td.contains('.'), view.is_empty()) {
                (false, false) => format!("{view}.{td}"),
                _ => td,
            };
            Ok(Regressor {
                measure: measure.to_string(),
                time_dimension: td,
            })
        })
        .collect()
}

/// A warehouse read that failed. The refusal names what was read; the warehouse's own error
/// (its host, its SQL, its relation names) is logged, never stored in the run's `error`
/// (DE-25).
pub fn read_failed(input: &str, what: &str, e: impl std::fmt::Display) -> DecisionError {
    tracing::warn!(input, error = %e, "decision run: reading {what} failed");
    refuse(
        input,
        "",
        format!("reading {what} failed in the warehouse; the server log has its error"),
    )
}

pub fn refuse(input: &str, entity: &str, why: impl Into<String>) -> DecisionError {
    DecisionError::Input(InputError {
        input: input.to_string(),
        entity: entity.to_string(),
        why: why.into(),
    })
}

fn text(spec: &InputSpec, key: &str) -> Option<String> {
    spec.params
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

impl Params {
    pub fn read(name: &str, spec: &InputSpec) -> Result<Self, DecisionError> {
        let need = |key: &str| {
            text(spec, key).ok_or_else(|| {
                refuse(
                    name,
                    "",
                    format!("a `{:?}` input needs `{key}`", spec.source).to_lowercase(),
                )
            })
        };
        let lookback = match spec.params.get("lookback") {
            None => None,
            Some(v) => match v.as_u64() {
                Some(n) if n > 0 => Some(n as usize),
                _ => {
                    return Err(refuse(
                        name,
                        "",
                        "`lookback` must be a whole number of steps > 0",
                    ));
                }
            },
        };
        let spread = (spec.params.get("spread"))
            .and_then(|s| s.get("relative"))
            .and_then(|r| r.as_f64());
        let measure = need("measure")?;
        // Qualified by the measure's view, so `day` and `sales.day` are one join group.
        let time_dimension = match (measure.split_once('.'), need("time_dimension")?) {
            (Some((view, _)), td) if !td.contains('.') => format!("{view}.{td}"),
            (_, td) => td,
        };
        let fit_only_when = text(spec, "fit_only_when");
        let censored = Censored::read(name, spec, fit_only_when.is_some())?;
        let regressors = regressors(name, spec, &time_dimension)?;
        Ok(Self {
            kind: spec.source,
            measure,
            time_dimension,
            fit_only_when,
            censored,
            lookback,
            floor: spec.params.get("floor").and_then(|f| f.as_f64()),
            group_by: text(spec, "group_by"),
            error_measure: text(spec, "error_measure"),
            spread,
            regressors,
        })
    }

    /// Whether the input resamples history dates (and so joins its group's draw).
    pub fn draws_dates(&self) -> bool {
        match self.kind {
            InputSourceKind::Forecast => self.error_measure.is_some(),
            _ => true,
        }
    }
}

/// One seasonal cycle in steps, for the default lookback (the fit's default periods).
pub fn season(unit: StepUnit) -> usize {
    match unit {
        StepUnit::Hour => 24,
        StepUnit::Day => 7,
        StepUnit::Week => 4,
    }
}

/// The fit floor in steps: 8 seasonal cycles of the default season, as
/// `fit_projection` demands (`min_history_buckets`). An hourly `projection` fits daily
/// totals, so its floor is the daily one in hours; other hourly inputs have no fit, so 8 days.
pub fn floor_steps(kind: InputSourceKind, unit: StepUnit) -> usize {
    use oxy_forecast::{Granularity, min_history_buckets};
    let daily = || min_history_buckets(Granularity::Day, &[season(StepUnit::Day)]);
    match (kind, unit) {
        (InputSourceKind::Projection, StepUnit::Hour) => 24 * daily(),
        (_, StepUnit::Hour) => 8 * season(unit),
        (_, StepUnit::Day) => daily(),
        (_, StepUnit::Week) => min_history_buckets(Granularity::Week, &[season(unit)]),
    }
}

/// R-b3's block length when no fit names a period.
pub fn default_block(unit: StepUnit) -> usize {
    match unit {
        StepUnit::Hour => 24,
        StepUnit::Day => 7,
        StepUnit::Week => 1,
    }
}

/// `lookback:` steps, else 8 seasonal cycles plus the horizon **[format]**. An hourly
/// `projection` fits daily totals, so its default is 8 weeks of days (the daily fit's floor)
/// in hours, a day more for the partial days at the window's ends, plus the horizon.
pub fn lookback(p: &Params, unit: StepUnit, horizon: usize) -> usize {
    let cycles = match (p.kind, unit) {
        (InputSourceKind::Projection, StepUnit::Hour) => (8 * 7 + 1) * 24,
        _ => 8 * season(unit),
    };
    p.lookback.unwrap_or(cycles + horizon)
}
