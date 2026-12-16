//! The decision writer's pure gates: the call's world and actions, finite numbers, and one row
//! per key.

use crate::batch::FeatureId;
use crate::error::{IssueCode, RowIssue, row_u32};
use crate::ports::PortError;
use crate::ports::store::DecisionKey;
use crate::rows::DecisionRows;
use crate::run_error::RunError;
use oxy_airdynamic_wire::world::WorldDef;
use std::collections::BTreeMap;

/// Every row's series is the world's (`world|…`) and its action is declared by a stage of
/// the world; any other refuses the whole call before any I/O.
pub(super) fn decisions_declared(def: &WorldDef, rows: &DecisionRows) -> Result<(), RunError> {
    let prefix = format!("{}|", def.name);
    if let Some(s) = rows.series.iter().find(|s| !s.0.starts_with(&prefix)) {
        return Err(PortError::Refused(format!(
            "decision series `{}` is not in world `{}`",
            s.0, def.name
        ))
        .into());
    }
    let declared = |a: &FeatureId| {
        def.stages
            .iter()
            .any(|st| st.action.iter().any(|x| *x == *a.0))
    };
    match rows.action.iter().find(|a| !declared(a)) {
        Some(a) => Err(PortError::Refused(format!(
            "action `{}` is not declared in world `{}`",
            a.0, def.name
        ))
        .into()),
        None => Ok(()),
    }
}

pub(super) fn decision_key(rows: &DecisionRows, r: usize) -> DecisionKey {
    DecisionKey {
        series: rows.series[r].clone(),
        t: rows.t[r],
        action: rows.action[r].clone(),
    }
}

/// The rows whose numbers are all finite, and a `NanValue` issue for each other row.
fn finite_decisions(rows: &DecisionRows) -> Result<(Vec<usize>, Vec<RowIssue>), RunError> {
    let (mut live, mut rejected) = (vec![], vec![]);
    for r in 0..rows.len() {
        let finite = rows.taken[r].is_finite()
            && [rows.recommended[r], rows.propensity[r]]
                .into_iter()
                .flatten()
                .all(f64::is_finite);
        if finite {
            live.push(r);
        } else {
            rejected.push(RowIssue {
                row: row_u32(r)?,
                code: IssueCode::NanValue,
            });
        }
    }
    Ok((live, rejected))
}

/// Row `a` and row `b` carry bit-equal values.
fn same_decision(rows: &DecisionRows, a: usize, b: usize) -> bool {
    let bits = |x: Option<f64>| x.map(f64::to_bits);
    rows.taken[a].to_bits() == rows.taken[b].to_bits()
        && bits(rows.recommended[a]) == bits(rows.recommended[b])
        && bits(rows.propensity[a]) == bits(rows.propensity[b])
        && rows.arm[a] == rows.arm[b]
        && rows.policy_version[a] == rows.policy_version[b]
}

/// The finite rows, one per key: bit-identical rows of a key collapse to the first; when any
/// row of a key differs, every row of it is rejected (`DuplicateId`). Rejections sorted by row.
pub(super) fn live_decisions(rows: &DecisionRows) -> Result<(Vec<usize>, Vec<RowIssue>), RunError> {
    let (finite, mut rejected) = finite_decisions(rows)?;
    let mut by_key: BTreeMap<DecisionKey, Vec<usize>> = BTreeMap::new();
    for r in finite {
        by_key.entry(decision_key(rows, r)).or_default().push(r);
    }
    let mut live = vec![];
    for rs in by_key.into_values() {
        if rs[1..].iter().all(|&b| same_decision(rows, rs[0], b)) {
            live.push(rs[0]);
            continue;
        }
        for r in rs {
            rejected.push(RowIssue {
                row: row_u32(r)?,
                code: IssueCode::DuplicateId,
            });
        }
    }
    live.sort_unstable();
    rejected.sort_by_key(|i| i.row);
    Ok((live, rejected))
}
