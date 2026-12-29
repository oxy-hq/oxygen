//! The goal and chance constraints, evaluated over per-scenario metric totals.
//!
//! `pNN(m)` is the type-7 quantile of metric `m`'s totals across scenarios and
//! `mean(m)` their arithmetic mean. A scenario whose map lacks a metric is skipped for
//! that metric. Nothing non-finite leaves as a number: a goal that is not finite scores
//! `value: None`; a constraint side that cannot be evaluated (no values, or not finite) is
//! a violation whose `lhs`/`rhs` is `None` for that side and whose `margin` is `None`.
//! With no scenarios nothing can be
//! evaluated: `value` is `None` and no constraint is violated (`feasible: true`).

use std::collections::BTreeSet;

use crate::expr::{CallSet, CmpOp, Compiled, Expr, Path, compile, parse};
use crate::metrics::{Totals, quantile};
use crate::spec::{GoalSpec, SpecError};

/// A compiled goal with its constraints.
#[derive(Clone, Debug)]
pub struct Goal {
    maximize: bool,
    objective: Side,
    constraints: Vec<Constraint>,
}

/// A compiled goal-language expression and what each of its slots reads.
#[derive(Clone, Debug)]
struct Side {
    expr: Compiled,
    /// Slot `i` reads `reads[i]`: `(quantile or None for mean, metric)`.
    reads: Vec<(Option<f64>, String)>,
}

#[derive(Clone, Debug)]
struct Constraint {
    text: String,
    op: CmpOp,
    lhs: Side,
    rhs: Side,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Score {
    /// Higher is better for both directions; `None` when not computable.
    pub value: Option<f64>,
    pub feasible: bool,
    pub violations: Vec<Violation>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Violation {
    pub constraint: String,
    /// `None` where this side could not be evaluated (no values, or not finite).
    pub lhs: Option<f64>,
    pub rhs: Option<f64>,
    /// How far off; > 0 (or 0 on a strict tie). `None` when either side could not be
    /// evaluated: there is no distance to report.
    pub margin: Option<f64>,
}

impl Goal {
    pub fn compile(
        goal: &GoalSpec,
        constraints: &[String],
        metrics: &[String],
    ) -> Result<Self, SpecError> {
        let mut problems = vec![];
        let (maximize, text) = match (&goal.maximize, &goal.minimize) {
            (Some(t), None) => (true, t),
            (None, Some(t)) => (false, t),
            _ => {
                return Err(SpecError {
                    problems: vec!["goal needs exactly one of maximize or minimize".into()],
                });
            }
        };
        let objective = parse(text)
            .map_err(|e| e.to_string())
            .and_then(|e| side(&e, metrics));
        let objective = objective
            .map_err(|e| problems.push(format!("goal: {e}")))
            .ok();
        let mut compiled = vec![];
        for c in constraints {
            match constraint(c, metrics) {
                Ok(c) => compiled.push(c),
                Err(e) => problems.push(format!("constraint `{c}`: {e}")),
            }
        }
        match objective {
            Some(objective) if problems.is_empty() => Ok(Self {
                maximize,
                objective,
                constraints: compiled,
            }),
            _ => Err(SpecError { problems }),
        }
    }

    /// The metrics the goal and its constraints read: all [`Goal::score`] looks at.
    pub fn reads(&self) -> BTreeSet<&str> {
        let sides = (self.constraints.iter()).flat_map(|c| [&c.lhs, &c.rhs]);
        std::iter::once(&self.objective)
            .chain(sides)
            .flat_map(|side| side.reads.iter().map(|(_, metric)| metric.as_str()))
            .collect()
    }

    pub fn score(&self, per_scenario: &Totals) -> Score {
        if per_scenario.is_empty() {
            return Score {
                value: None,
                feasible: true,
                violations: vec![],
            };
        }
        let value = self
            .objective
            .eval(per_scenario)
            .filter(|v| v.is_finite())
            .map(|v| if self.maximize { v } else { -v });
        let violations: Vec<Violation> = self
            .constraints
            .iter()
            .filter_map(|c| c.check(per_scenario))
            .collect();
        Score {
            value,
            feasible: violations.is_empty(),
            violations,
        }
    }
}

fn side(e: &Expr, metrics: &[String]) -> Result<Side, String> {
    let mut next = 0;
    let expr = compile(e, CallSet::Goal, &mut |_: &Path| {
        next += 1;
        Some(next - 1)
    })
    .map_err(|e| e.to_string())?;
    let mut reads = vec![(None, String::new()); expr.goal_calls().len()];
    for gc in expr.goal_calls() {
        if !metrics.contains(&gc.metric) {
            return Err(format!("unknown metric `{}`", gc.metric));
        }
        let q = gc
            .call
            .strip_prefix('p')
            .and_then(|d| d.parse::<f64>().ok());
        reads[gc.slot] = (q.map(|q| q / 100.0), gc.metric.clone());
    }
    Ok(Side { expr, reads })
}

fn constraint(text: &str, metrics: &[String]) -> Result<Constraint, String> {
    let Expr::Cmp(op, l, r) = parse(text).map_err(|e| e.to_string())? else {
        return Err("a constraint is one comparison (<, <=, >, >=)".into());
    };
    if matches!(op, CmpOp::Eq | CmpOp::Ne) {
        return Err("equality constraints are refused: a quantile never meets them exactly".into());
    }
    Ok(Constraint {
        text: text.into(),
        op,
        lhs: side(&l, metrics)?,
        rhs: side(&r, metrics)?,
    })
}

impl Side {
    /// `None` when a read has no values; may return a non-finite number.
    fn eval(&self, totals: &Totals) -> Option<f64> {
        let cols: Vec<[f64; 1]> = self
            .reads
            .iter()
            .map(|(q, m)| read(totals, *q, m).map(|v| [v]))
            .collect::<Option<_>>()?;
        let refs: Vec<&[f64]> = cols.iter().map(|c| c.as_slice()).collect();
        self.expr.eval_columns(&refs, 1).first().copied()
    }
}

fn read(totals: &Totals, q: Option<f64>, metric: &str) -> Option<f64> {
    let mut vals = Vec::with_capacity(totals.len());
    vals.extend(totals.values().filter_map(|m| m.get(metric).copied()));
    if vals.is_empty() {
        return None;
    }
    vals.sort_unstable_by(f64::total_cmp);
    match q {
        Some(q) => quantile(&vals, q),
        None => Some(vals.iter().sum::<f64>() / vals.len() as f64),
    }
}

impl Constraint {
    fn check(&self, totals: &Totals) -> Option<Violation> {
        let side = |s: &Side| s.eval(totals).filter(|v| v.is_finite());
        let (lhs, rhs) = (side(&self.lhs), side(&self.rhs));
        let (Some(lhs), Some(rhs)) = (lhs, rhs) else {
            return Some(Violation {
                constraint: self.text.clone(),
                lhs,
                rhs,
                margin: None,
            });
        };
        let (violated, margin) = match self.op {
            CmpOp::Le => (lhs > rhs, lhs - rhs),
            CmpOp::Lt => (lhs >= rhs, lhs - rhs),
            CmpOp::Ge => (lhs < rhs, rhs - lhs),
            _ => (lhs <= rhs, rhs - lhs),
        };
        violated.then(|| Violation {
            constraint: self.text.clone(),
            lhs: Some(lhs),
            rhs: Some(rhs),
            margin: Some(margin),
        })
    }
}

/// Indices best first: feasible before infeasible; feasible by value descending (`None`
/// last); infeasible by total margin ascending, an unevaluable constraint counting as the
/// worst possible margin; ties keep input order.
pub fn rank(scores: &[Score]) -> Vec<usize> {
    let total = |s: &Score| {
        (s.violations.iter())
            .map(|v| v.margin.unwrap_or(f64::MAX))
            .sum::<f64>()
    };
    let mut idx: Vec<usize> = (0..scores.len()).collect();
    idx.sort_by(|&a, &b| {
        let (x, y) = (&scores[a], &scores[b]);
        y.feasible
            .cmp(&x.feasible)
            .then_with(|| match (x.feasible, &x.value, &y.value) {
                (true, Some(p), Some(q)) => q.total_cmp(p),
                (true, Some(_), None) => std::cmp::Ordering::Less,
                (true, None, Some(_)) => std::cmp::Ordering::Greater,
                (false, ..) => total(x).total_cmp(&total(y)),
                _ => std::cmp::Ordering::Equal,
            })
    });
    idx
}

#[cfg(test)]
mod tests;
