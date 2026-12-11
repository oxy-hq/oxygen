//! What the step loop refuses: module columns of the wrong length or missing, schedules it
//! cannot honour, and any value that is not finite (or not whole, for `int` state): the
//! module's actions and starting point, coefficients, adjusted inputs, state and outputs.

use std::collections::BTreeMap;

use super::Run;
use crate::DecisionError;
use crate::business_logic::{DeclaredBusinessLogic, schedule};
use crate::frame::Frame;
use crate::module::{BusinessLogicOut, ModuleError};
use crate::spec::{PolicyRef, StateType};

fn refuse(export: &str, t: usize, why: String) -> ModuleError {
    ModuleError {
        export: export.to_string(),
        t,
        why,
        row: None,
    }
}

/// A module export's own error at step `t`. One naming an in-batch row is located (the
/// candidate is renumbered by the caller); a row outside the batch cannot be, and says so.
pub(super) fn located(run: &Run, t: usize, e: ModuleError) -> DecisionError {
    match e.row {
        Some(row) if row < run.rows => {
            let (candidate, scenario, entity) = run.locate(row);
            DecisionError::ModuleAt {
                export: e.export,
                entity,
                scenario,
                candidate,
                t,
                why: e.why,
            }
        }
        Some(row) => DecisionError::Module(ModuleError {
            why: format!(
                "{} (it named row {row}, outside the batch's {} rows)",
                e.why, run.rows
            ),
            ..e
        }),
        None => e.into(),
    }
}

/// `column` must hold one value per row.
fn has_rows(
    export: &str,
    t: usize,
    column: &str,
    col: &[f64],
    rows: usize,
) -> Result<(), ModuleError> {
    if col.len() == rows {
        return Ok(());
    }
    Err(refuse(
        export,
        t,
        format!(
            "column `{column}` has {} values, expected {rows}",
            col.len()
        ),
    ))
}

/// Merge a policy's action columns into `actions`; a later policy may overwrite a field.
/// Every value must be finite: a comparison downstream would otherwise absorb a NaN.
pub(super) fn merge_actions(
    run: &Run,
    export: &str,
    t: usize,
    out: Frame,
    actions: &mut Frame,
) -> Result<(), DecisionError> {
    let rows = actions.len();
    for name in out.names() {
        let col = out.get(name).unwrap_or_default();
        has_rows(export, t, name, col, rows)?;
        values(run, t, name, (col, 1), false)?;
        actions
            .insert(name, col.to_vec())
            .map_err(|e| refuse(export, t, e.to_string()))?;
    }
    Ok(())
}

/// Every action field the declared business logic reads must have been set by a policy.
pub(super) fn action_fields(
    bl: &DeclaredBusinessLogic,
    actions: &Frame,
    policies: &[PolicyRef],
    t: usize,
) -> Result<(), ModuleError> {
    let Some(missing) = bl.action_fields().iter().find(|f| actions.get(f).is_none()) else {
        return Ok(());
    };
    let exports: Vec<&str> = policies.iter().map(|p| p.export.as_str()).collect();
    Err(refuse(
        &exports.join(", "),
        t,
        format!("no policy set action field `{missing}`, which the business logic reads"),
    ))
}

/// Every action an action edge reads (one that is not a parameter) was set this step.
pub(super) fn edge_actions(run: &Run, actions: &Frame, t: usize) -> Result<(), ModuleError> {
    let Some(missing) = (run.lagged.action_sources().iter()).find(|a| actions.get(a).is_none())
    else {
        return Ok(());
    };
    let edge = (run.plan.causal.edges().iter())
        .find(|e| e.spec().action.as_deref() == Some(missing.as_str()))
        .map_or("", |e| e.name());
    let exports: Vec<&str> = (run.plan.spec.policies.iter())
        .map(|p| p.export.as_str())
        .collect();
    Err(refuse(
        &exports.join(", "),
        t,
        format!("no policy set action field `{missing}`, which causal edge `{edge}` reads"),
    ))
}

/// Take coded business logic's state, outputs and schedules; returns the outputs.
pub(super) fn apply_coded(
    run: &mut Run,
    export: &str,
    t: usize,
    out: BusinessLogicOut,
) -> Result<Frame, DecisionError> {
    let rows = run.rows;
    let spec = run.plan.spec;
    let mut state = Frame::new(rows);
    for (name, ty) in &spec.state {
        if *ty == StateType::Delay {
            continue;
        }
        state
            .insert(
                name,
                required(&out.state, "state", name, (export, t), rows)?.to_vec(),
            )
            .map_err(|e| refuse(export, t, e.to_string()))?;
    }
    let mut outputs = Frame::new(rows);
    for name in &spec.outputs {
        outputs
            .insert(
                name,
                required(&out.outputs, "output", name, (export, t), rows)?.to_vec(),
            )
            .map_err(|e| refuse(export, t, e.to_string()))?;
    }
    schedules(run, export, t, &out.schedule)?;
    run.state = state;
    Ok(outputs)
}

fn required<'f>(
    f: &'f Frame,
    kind: &str,
    name: &str,
    (export, t): (&str, usize),
    rows: usize,
) -> Result<&'f [f64], ModuleError> {
    let col = f
        .get(name)
        .ok_or_else(|| refuse(export, t, format!("returned no {kind} column `{name}`")))?;
    has_rows(export, t, name, col, rows)?;
    Ok(col)
}

/// Put each returned `(qty, lag)` in flight, refused as declared business logic refuses.
fn schedules(
    run: &mut Run,
    export: &str,
    t: usize,
    sched: &BTreeMap<String, (Vec<f64>, Vec<f64>)>,
) -> Result<(), DecisionError> {
    for (line, (qty, lag)) in sched {
        if !run.lines.contains(line) {
            return Err(refuse(export, t, format!("`{line}` is not a delay line")).into());
        }
        has_rows(export, t, &format!("{line}.schedule qty"), qty, run.rows)?;
        has_rows(export, t, &format!("{line}.schedule lag"), lag, run.rows)?;
        schedule(&mut run.delays, line, t, qty, lag)
            .map_err(|(row, why)| run.schedule_refused(export, line, row, t, why))?;
    }
    Ok(())
}

/// The starting point, at step 0: state (whole for `int`), attributes, history windows and
/// causal coefficients all finite.
pub(super) fn start(run: &Run) -> Result<(), DecisionError> {
    state(run, 0)?;
    every(run, 0, &run.attributes)?;
    every(run, 0, &run.coef)?;
    let stride = run.history.length.max(1);
    for (name, series) in &run.history.series {
        values(run, 0, name, (series, stride), false)?;
    }
    Ok(())
}

/// Every state and output value finite, every `int` state value whole.
pub(super) fn finite(run: &Run, t: usize, outputs: &Frame) -> Result<(), DecisionError> {
    state(run, t)?;
    for name in &run.plan.spec.outputs {
        if let Some(col) = outputs.get(name) {
            values(run, t, name, (col, 1), false)?;
        }
    }
    Ok(())
}

/// Every column of a per-row frame finite (adjusted inputs, attributes, coefficients).
pub(super) fn every(run: &Run, t: usize, f: &Frame) -> Result<(), DecisionError> {
    for name in f.names() {
        values(run, t, name, (f.get(name).unwrap_or_default(), 1), false)?;
    }
    Ok(())
}

fn state(run: &Run, t: usize) -> Result<(), DecisionError> {
    for (name, ty) in &run.plan.spec.state {
        if *ty == StateType::Delay {
            continue;
        }
        if let Some(col) = run.state.get(name) {
            values(run, t, name, (col, 1), *ty == StateType::Int)?;
        }
    }
    Ok(())
}

/// `col` holds `stride` values per row; the first bad one is located by its row.
fn values(
    run: &Run,
    t: usize,
    field: &str,
    (col, stride): (&[f64], usize),
    int: bool,
) -> Result<(), DecisionError> {
    let bad = col
        .iter()
        .position(|v| !v.is_finite() || (int && v.fract() != 0.0));
    let Some(at) = bad else {
        return Ok(());
    };
    let (candidate, scenario, entity) = run.locate(at / stride);
    let field = field.to_string();
    let value = col[at];
    Err(if value.is_finite() {
        DecisionError::NotIntegral {
            field,
            entity,
            scenario,
            candidate,
            t,
            value,
        }
    } else {
        DecisionError::NonFinite {
            field,
            entity,
            scenario,
            candidate,
            t,
        }
    })
}
