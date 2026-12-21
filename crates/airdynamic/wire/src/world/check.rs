//! Shape checks `parse_world` runs after deserialising: cross-references, ranges and names.

use super::{
    CusumDef, DetectorDefs, ProducerDef, ProducerSource, ReferenceKind, ScoringDef,
    SupportDetectorDef, TargetKind, WorldDef,
};
use crate::error::WireError;

pub(super) fn refuse(path: impl Into<String>, reason: impl Into<String>) -> WireError {
    WireError::Definition {
        path: path.into(),
        reason: reason.into(),
    }
}

/// Every check, in the order a refusal is reported.
pub(super) fn world(w: &WorldDef) -> Result<(), WireError> {
    check_observe(w)?;
    check_unique_names(w)?;
    check_targets(w)?;
    check_producers(w)?;
    check_events(w)?;
    check_scoring(&w.scoring)?;
    check_references(w)?;
    check_detectors(&w.detectors)?;
    Ok(())
}

/// A world declares a module or `observe: exact`, never both and never neither; an `exact`
/// world has nothing for a module to do, so it refuses the features that need one.
fn check_observe(w: &WorldDef) -> Result<(), WireError> {
    match (&w.module, &w.observe) {
        (None, None) => Err(refuse(
            "module",
            "world declares neither module nor observe: exact",
        )),
        (Some(_), Some(_)) => Err(refuse(
            "observe",
            "world declares both module and observe: exact",
        )),
        (Some(_), None) => Ok(()),
        (None, Some(_)) => check_exact(w),
    }
}

fn check_exact(w: &WorldDef) -> Result<(), WireError> {
    const WHY: &str = "an observe: exact world has no module";
    for (i, s) in w.stages.iter().enumerate() {
        for (field, set) in [
            ("derived", !s.derived.is_empty()),
            ("auxiliary", !s.auxiliary.is_empty()),
        ] {
            if set {
                return Err(refuse(format!("stages[{i}].{field}"), WHY));
            }
        }
    }
    if !w.events.is_empty() {
        return Err(refuse("events[0]", WHY));
    }
    if let Some(i) = w
        .producers
        .iter()
        .position(|p| p.source == ProducerSource::Warehouse)
    {
        return Err(refuse(format!("producers[{i}].source"), WHY));
    }
    Ok(())
}

/// Stage, target, producer and event names are unique within their list.
fn check_unique_names(w: &WorldDef) -> Result<(), WireError> {
    let lists: [(&str, Vec<&str>); 4] = [
        ("stages", w.stages.iter().map(|s| s.name.as_str()).collect()),
        (
            "targets",
            w.targets.iter().map(|t| t.name.as_str()).collect(),
        ),
        (
            "producers",
            w.producers.iter().map(|p| p.name.as_str()).collect(),
        ),
        ("events", w.events.iter().map(|e| e.name.as_str()).collect()),
    ];
    for (list, names) in &lists {
        let dup = (1..names.len()).find(|&i| names[..i].contains(&names[i]));
        if let Some(i) = dup {
            return Err(refuse(
                format!("{list}[{i}].name"),
                format!("duplicate name `{}`", names[i]),
            ));
        }
    }
    Ok(())
}

/// `seasonal_naive` reads one season back, so every stage a target lives on declares a
/// `season` of at least one step.
fn check_references(w: &WorldDef) -> Result<(), WireError> {
    if !w.scoring.references.contains(&ReferenceKind::SeasonalNaive) {
        return Ok(());
    }
    let seasonless = w.stages.iter().enumerate().find(|(_, s)| {
        s.season.is_none_or(|n| n == 0) && w.targets.iter().any(|t| t.stage == s.name)
    });
    match seasonless {
        Some((i, _)) => Err(refuse(
            format!("stages[{i}].season"),
            "ref seasonal_naive needs a season of at least 1 step",
        )),
        None => Ok(()),
    }
}

/// The bounds the detector kernels accept, checked at parse time (design §8.4).
fn check_detectors(d: &DetectorDefs) -> Result<(), WireError> {
    if let Some(c) = &d.cusum {
        check_cusum(c)?;
    }
    if let Some(l) = &d.lag1
        && !(l.fdr > 0.0 && l.fdr <= 1.0)
    {
        return Err(refuse("detectors.lag1.fdr", "must be inside (0, 1]"));
    }
    match &d.support {
        Some(s) => check_support(s),
        None => Ok(()),
    }
}

fn check_cusum(c: &CusumDef) -> Result<(), WireError> {
    let at = |f: &str| format!("detectors.cusum.{f}");
    if !(c.shift_sd.is_finite() && c.shift_sd > 0.0) {
        return Err(refuse(at("shift_sd"), "must be finite and > 0"));
    }
    if !(2..=100_000).contains(&c.arl0_steps) {
        return Err(refuse(at("arl0_steps"), "must be in 2..=100000"));
    }
    if c.close_after < 1 {
        return Err(refuse(at("close_after"), "must be at least 1"));
    }
    if c.horizons.is_empty() || c.horizons.contains(&0) {
        return Err(refuse(
            at("horizons"),
            "needs at least one horizon, each positive",
        ));
    }
    Ok(())
}

fn check_support(s: &SupportDetectorDef) -> Result<(), WireError> {
    if s.bins < 1 {
        return Err(refuse("detectors.support.bins", "must be at least 1"));
    }
    if !(s.tail >= 0.0 && s.tail < 0.5) {
        return Err(refuse("detectors.support.tail", "must be in [0, 0.5)"));
    }
    Ok(())
}

fn check_targets(w: &WorldDef) -> Result<(), WireError> {
    for (i, t) in w.targets.iter().enumerate() {
        if !w.stages.iter().any(|s| s.name == t.stage) {
            return Err(refuse(
                format!("targets[{i}].stage"),
                format!("unknown stage `{}`", t.stage),
            ));
        }
        let [lo, hi] = t.support;
        if lo.is_nan() || hi.is_nan() || lo >= hi {
            return Err(refuse(
                format!("targets[{i}].support"),
                "support needs lo < hi, and no NaN",
            ));
        }
        if let Some(g) = &t.given {
            let ok = w
                .targets
                .iter()
                .any(|o| o.name == *g && o.kind == TargetKind::Occurrence);
            if !ok {
                let why = format!("`{g}` is not an occurrence target");
                return Err(refuse(format!("targets[{i}].given"), why));
            }
        }
    }
    Ok(())
}

fn check_producers(w: &WorldDef) -> Result<(), WireError> {
    let known = |n: &str| w.targets.iter().any(|t| t.name == n);
    for (i, p) in w.producers.iter().enumerate() {
        let at = |f: &str| format!("producers[{i}].{f}");
        let refusal = match p.source {
            ProducerSource::Push => check_push(p, &known),
            ProducerSource::Warehouse => check_warehouse(p, &known),
        };
        if let Some((field, reason)) = refusal {
            return Err(refuse(at(field), reason));
        }
    }
    Ok(())
}

/// The first field whose flag equals `want`.
fn first_flagged(fields: &[(&'static str, bool)], want: bool) -> Option<&'static str> {
    fields.iter().find(|(_, set)| *set == want).map(|(f, _)| *f)
}

/// A push producer names known `targets` and none of the warehouse fields.
fn check_push(p: &ProducerDef, known: &dyn Fn(&str) -> bool) -> Option<(&'static str, String)> {
    let Some(targets) = &p.targets else {
        return Some(("targets", "a push producer needs targets".into()));
    };
    if let Some(n) = targets.iter().find(|n| !known(n)) {
        return Some(("targets", format!("unknown target `{n}`")));
    }
    if let Some(k) = p.from.keys().find(|k| !targets.contains(k)) {
        return Some((
            "from",
            format!("`{k}` is not one of this producer's targets"),
        ));
    }
    let stray = [
        ("target", p.target.is_some()),
        ("rows", p.rows.is_some()),
        ("issued_at", p.issued_at.is_some()),
        ("model_version", p.model_version.is_some()),
        ("available_lag", !p.available_lag.is_empty()),
    ];
    first_flagged(&stray, true).map(|f| (f, "a push producer refuses warehouse fields".into()))
}

/// A warehouse producer names one known `target` plus `rows`, `issued_at` and `model_version`.
fn check_warehouse(
    p: &ProducerDef,
    known: &dyn Fn(&str) -> bool,
) -> Option<(&'static str, String)> {
    if p.targets.is_some() {
        return Some(("targets", "a warehouse producer refuses `targets`".into()));
    }
    if !p.from.is_empty() {
        return Some(("from", "a warehouse producer refuses `from`".into()));
    }
    let Some(target) = &p.target else {
        return Some(("target", "a warehouse producer needs target".into()));
    };
    if !known(target) {
        return Some(("target", format!("unknown target `{target}`")));
    }
    let need = [
        ("rows", p.rows.is_some()),
        ("issued_at", p.issued_at.is_some()),
        ("model_version", p.model_version.is_some()),
    ];
    first_flagged(&need, false).map(|f| (f, format!("a warehouse producer needs {f}")))
}

fn check_events(w: &WorldDef) -> Result<(), WireError> {
    for (i, e) in w.events.iter().enumerate() {
        if !w.targets.iter().any(|t| t.name == e.target) {
            return Err(refuse(
                format!("events[{i}].target"),
                format!("unknown target `{}`", e.target),
            ));
        }
        if !open_unit(e.foresight_threshold) {
            return Err(refuse(
                format!("events[{i}].foresight_threshold"),
                "must be inside (0, 1)",
            ));
        }
    }
    Ok(())
}

fn open_unit(x: f64) -> bool {
    x > 0.0 && x < 1.0
}

/// Every coverage level inside (0, 1), each once: a repeated level would score two
/// `score_levels` rows under one key in one run.
fn check_coverage(levels: &[f64]) -> Result<(), WireError> {
    if !levels.iter().all(|c| open_unit(*c)) {
        return Err(refuse(
            "scoring.coverage",
            "every level must be inside (0, 1)",
        ));
    }
    let mut sorted = levels.to_vec();
    sorted.sort_by(f64::total_cmp);
    if sorted.windows(2).any(|w| w[0] == w[1]) {
        return Err(refuse("scoring.coverage", "each level may appear once"));
    }
    Ok(())
}

fn check_scoring(s: &ScoringDef) -> Result<(), WireError> {
    if s.settle_after < s.observation_lag {
        return Err(refuse(
            "scoring.settle_after",
            "must be at least observation_lag",
        ));
    }
    if s.horizons.is_empty() || s.horizons.contains(&0) {
        return Err(refuse(
            "scoring.horizons",
            "needs at least one horizon, each positive",
        ));
    }
    check_coverage(&s.coverage)?;
    if !open_unit(s.coverage_floor) {
        return Err(refuse("scoring.coverage_floor", "must be inside (0, 1)"));
    }
    Ok(())
}
