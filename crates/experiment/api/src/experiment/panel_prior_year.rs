//! `design.comparison: prior_year` — each unit's own series a year earlier, as
//! an extra, untreated unit of the panel.
//!
//! A change every unit got at once leaves no untreated unit to compare with, so
//! each unit stands in for itself: its value `shift` periods ago is copied onto
//! today's period under the name [`prior_year_name`]. The waves estimator then
//! reads the treated units against those copies over the same windows, a
//! difference-in-differences against last year that needs no engine change.
//! Pure; [`super::panel::fetch_panel`] calls it.

use std::collections::BTreeSet;

use oxy_airlayer_compat::engine::experiment::{
    DroppedUnit, PanelMatrix, panel_dropping_sparse_units,
};
use serde_json::{Map, Value};

use super::panel::{PanelOutcome, PanelRefusal, PanelSpec};
use super::panel_rows::rows_to_triples;

/// Appended to a unit's name to name its series a year earlier.
pub const PRIOR_YEAR_SUFFIX: &str = " (a year earlier)";

/// The name of `unit`'s series a year earlier.
pub fn prior_year_name(unit: &str) -> String {
    format!("{unit}{PRIOR_YEAR_SUFFIX}")
}

/// The unit a name pairs with: a copy's original, or an original's copy.
fn partner(unit: &str) -> String {
    match unit.strip_suffix(PRIOR_YEAR_SUFFIX) {
        Some(original) => original.to_string(),
        None => prior_year_name(unit),
    }
}

/// The triples plus each unit's copy `shift` periods on, both kept only over the
/// periods where every unit's copy can exist: from the earliest period plus
/// `shift` to the latest. Empty when the history is shorter than `shift`.
pub fn with_prior_year(triples: Vec<(String, i64, f64)>, shift: i64) -> Vec<(String, i64, f64)> {
    let (Some(first), Some(last)) = (
        triples.iter().map(|t| t.1).min(),
        triples.iter().map(|t| t.1).max(),
    ) else {
        return Vec::new();
    };
    let shared = (first + shift)..=last;
    let copies: Vec<_> = triples
        .iter()
        .map(|(u, d, v)| (prior_year_name(u), d + shift, *v))
        .collect();
    triples
        .into_iter()
        .chain(copies)
        .filter(|t| shared.contains(&t.1))
        .collect()
}

/// [`panel_dropping_sparse_units`] that never keeps half a pair: a unit dropped
/// for sparse history takes its partner with it, listed with why.
pub fn thinned_in_pairs(
    mut triples: Vec<(String, i64, f64)>,
    floor: f64,
) -> (PanelMatrix, Vec<DroppedUnit>) {
    let mut all_dropped: Vec<DroppedUnit> = Vec::new();
    // Taking a partner out can only shorten the panel's days, never lengthen
    // them, so each pass drops at least one pair or settles: it ends.
    loop {
        let (panel, dropped) = panel_dropping_sparse_units(triples.clone(), floor);
        let gone: BTreeSet<String> = dropped.iter().map(|d| d.unit.clone()).collect();
        let partners: Vec<DroppedUnit> = dropped
            .iter()
            .filter(|d| !gone.contains(&partner(&d.unit)))
            .map(|d| DroppedUnit {
                unit: partner(&d.unit),
                reason: format!("its pair `{}` was left out: {}", d.unit, d.reason),
            })
            .collect();
        all_dropped.extend(dropped);
        if partners.is_empty() {
            all_dropped.sort_by(|a, b| a.unit.cmp(&b.unit));
            return (panel, all_dropped);
        }
        let out: BTreeSet<String> = gone
            .into_iter()
            .chain(partners.iter().map(|d| d.unit.clone()))
            .collect();
        all_dropped.extend(partners);
        triples.retain(|t| !out.contains(&t.0));
    }
}

/// Rows → the panel with each unit's year-earlier copy, thinned in pairs when
/// `floor` is set. A history too short to hold a single period of both is a
/// refusal returned as a value: a retry will not lengthen it.
pub fn rows_to_prior_year(
    rows: &[Map<String, Value>],
    spec: &PanelSpec,
    shift: i64,
    floor: Option<f64>,
) -> Result<PanelOutcome, PanelRefusal> {
    if rows.is_empty() {
        return Ok(PanelOutcome::NoHistory {
            measure: spec.measure.clone(),
            entity: spec.entity.clone(),
        });
    }
    let paired = with_prior_year(rows_to_triples(rows, spec)?, shift);
    if paired.is_empty() {
        return Ok(PanelOutcome::Refused {
            reason: format!(
                "design.comparison is prior_year, which reads each unit against its own {} a \
                 year earlier, but {} holds less than a year of history before the period read",
                spec.entity, spec.measure
            ),
        });
    }
    Ok(match floor {
        Some(floor) => {
            let (panel, dropped) = thinned_in_pairs(paired, floor);
            PanelOutcome::Thinned { panel, dropped }
        }
        None => PanelOutcome::Panel(PanelMatrix::from_triples(paired)),
    })
}

#[cfg(test)]
#[path = "panel_prior_year_tests.rs"]
mod tests;
