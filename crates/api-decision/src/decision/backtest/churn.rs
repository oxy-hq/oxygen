//! Backtest entity churn (ruling B14): an entity of today's list that the window's data
//! cannot replay is skipped and listed, not refused. The rest are backtested as usual.
//!
//! What the reader can tell, per entity, in this order (the first reason found is named):
//!
//! - [`NEW`]: no row of a fitted input's `measure` in the lookback before the window's
//!   start (it opened inside or after the window, or its history is older than the lookback);
//! - [`UNDER_FIT_FLOOR`]: its first row there leaves fewer buckets before the window's start
//!   than the fit floor (ruling B9's check, which `optimize` and `evaluate` still refuse on);
//! - [`NO_ACTUALS`]: an input's or compared output's `measure` returned nothing for it over
//!   the whole window (it closed before the window, or never reports that measure).
//!
//! An entity whose rows stop *inside* the window is not told apart from one that sold
//! nothing on its last days: the buckets after its last row read as 0 (ruling B5′).
//! A run with every entity skipped is refused with a count per reason (`run.error` names
//! no entity; the first few are logged).

use std::collections::BTreeMap;

use oxy_decision::DecisionError;
use oxy_decision::spec::InputSourceKind;
use serde::Serialize;

use super::super::inputs::fetch::Fetched;
use super::super::inputs::params::{floor_steps, refuse};
use super::actuals::range;

pub const NEW: &str = "new";
pub const UNDER_FIT_FLOOR: &str = "under_fit_floor";
pub const NO_ACTUALS: &str = "no_actuals";

/// One entity the backtest left out: a stable `reason` code and what the reader saw.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Skipped {
    pub entity: String,
    pub reason: &'static str,
    pub detail: String,
}

/// How many skipped entities a refusal logs.
const NAMED: usize = 5;

/// The key `f`'s history is read by for `entity`: its `group_by` pool for a pooled
/// empirical input (`None` when it has none: the view refuses that itself).
fn key<'a>(f: &'a Fetched, entity: &'a str) -> Option<&'a str> {
    let pooled = f.params.kind == InputSourceKind::Empirical && f.params.group_by.is_some();
    match pooled {
        true => f.pool.get(entity).map(String::as_str),
        false => Some(entity),
    }
}

/// `entity`'s reason to be skipped by input `name`'s history, if it has one.
fn by_history(name: &str, f: &Fetched, entity: &str) -> Option<(&'static str, String)> {
    let grid = f.grid?;
    let key = key(f, entity)?;
    let pool = match key == entity {
        true => String::new(),
        false => format!(" (its `group_by` pool `{key}`)"),
    };
    let lookback = range(&grid, 0, grid.len);
    let measure = &f.params.measure;
    let first = (f.history.get(key)).and_then(|v| v.iter().position(Option::is_some));
    let Some(first) = first else {
        let why = format!(
            "input `{name}`: `{measure}` has no row for it{pool} in the lookback before the \
             window's start ({lookback})"
        );
        return Some((NEW, why));
    };
    let (got, floor) = (grid.len - first, floor_steps(f.params.kind, grid.unit));
    (got < floor).then(|| {
        let why = format!(
            "input `{name}`: {got} bucket(s) of history{pool} before the window's start, \
             under the fit floor of {floor} (8 seasonal cycles)"
        );
        (UNDER_FIT_FLOOR, why)
    })
}

/// Per entity, why its history before the window's start cannot be fitted: the first
/// fitted input (by name) that says so. Inputs that fit nothing are not asked.
pub fn young(
    fetched: &BTreeMap<String, Fetched>,
    entities: &[String],
) -> BTreeMap<String, (&'static str, String)> {
    let mut out = BTreeMap::new();
    for e in entities {
        let found = (fetched.iter()).find_map(|(name, f)| by_history(name, f, e));
        if let Some(why) = found {
            out.insert(e.clone(), why);
        }
    }
    out
}

/// The entities left to backtest, in the run's order, and the skipped ones: a history
/// reason ([`young`]) before a missing actual (`no_actuals`, per entity what was missing).
/// Refused when none is left.
pub fn keep(
    entities: &[String],
    mut young: BTreeMap<String, (&'static str, String)>,
    mut no_actuals: BTreeMap<String, String>,
) -> Result<(Vec<String>, Vec<Skipped>), DecisionError> {
    let (mut kept, mut skipped) = (Vec::new(), Vec::new());
    for e in entities {
        let reason =
            (young.remove(e)).or_else(|| no_actuals.remove(e).map(|why| (NO_ACTUALS, why)));
        match reason {
            Some((reason, detail)) => skipped.push(Skipped {
                entity: e.clone(),
                reason,
                detail,
            }),
            None => kept.push(e.clone()),
        }
    }
    if kept.is_empty() {
        return Err(refuse("", "", nothing_left(&skipped)));
    }
    Ok((kept, skipped))
}

/// The refusal's text: a count per reason and no entity, since `run.error` stays visible
/// to a caller narrowed away from some of them (review M2). The first few are logged.
fn nothing_left(skipped: &[Skipped]) -> String {
    for s in skipped.iter().take(NAMED) {
        tracing::info!(entity = %s.entity, reason = s.reason, detail = %s.detail,
            "decision backtest: entity skipped");
    }
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for s in skipped {
        *counts.entry(s.reason).or_default() += 1;
    }
    let counts: Vec<String> = (counts.into_iter())
        .map(|(reason, n)| format!("{n} {reason}"))
        .collect();
    format!(
        "no entity is left to backtest: all {} were skipped ({})",
        skipped.len(),
        counts.join(", ")
    )
}
