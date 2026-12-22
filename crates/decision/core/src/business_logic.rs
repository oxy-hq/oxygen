//! Declared business logic: an ordered list of statements, compiled once and run one
//! column at a time each step, with step-local names and delay lines.
//!
//! Statements (a list item may hold several, split on top-level `;`): `x = e`,
//! `x += e`, `x -= e` and `line.schedule(qty, after: lag)`; an expression may call
//! `line.arrive()` (at most once per line), which reads that step's arrivals.

use std::collections::{BTreeMap, BTreeSet};

use crate::delay::DelayLines;
use crate::expr::Compiled;
use crate::frame::Frame;
use crate::spec::{SpecError, StateType};

mod compile;
mod parse;
#[cfg(test)]
mod tests;

/// The names business logic may use, from the spec.
pub struct BusinessLogicScope<'a> {
    pub state: &'a BTreeMap<String, StateType>,
    pub inputs: &'a [String],
    pub outputs: &'a [String],
    pub attributes: &'a [String],
    pub parameters: &'a [String],
    pub causal: &'a [String],
}

/// One step's read-only columns, one value per row.
pub struct BusinessLogicEnv<'a> {
    pub actions: &'a Frame,
    pub inputs: &'a Frame,
    pub attributes: &'a Frame,
    pub parameters: &'a Frame,
    pub causal: &'a Frame,
}

/// A statement that could not run on a row. `row` is 0 when a whole column is at fault.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("business logic `{statement}`, row {row}: {why}")]
pub struct BusinessLogicError {
    pub statement: String,
    pub row: usize,
    pub why: String,
}

/// Why [`DeclaredBusinessLogic::run_steps`] stopped: a refused schedule keeps its line and
/// row, so the step loop can name the entity, scenario and candidate.
pub(crate) enum RunFailure {
    Statement(BusinessLogicError),
    Schedule {
        statement: String,
        line: String,
        row: usize,
        why: String,
    },
}

impl From<RunFailure> for BusinessLogicError {
    fn from(f: RunFailure) -> Self {
        match f {
            RunFailure::Statement(e) => e,
            RunFailure::Schedule {
                statement,
                row,
                why,
                ..
            } => Self {
                statement,
                row,
                why,
            },
        }
    }
}

/// What the statements write each step besides state. One set serves a whole batch, so a
/// step allocates no column for them.
pub(crate) struct Written {
    pub(crate) outputs: Frame,
    locals: Vec<Vec<f64>>,
}

impl Written {
    pub(crate) fn new(rows: usize) -> Self {
        Self {
            outputs: Frame::new(rows),
            locals: Vec::new(),
        }
    }
}

/// Where a slot's column comes from.
#[derive(Clone, Debug, PartialEq)]
enum Source {
    State(String),
    Input(String),
    Output(usize),
    Attribute(String),
    Parameter(String),
    Causal(String),
    Action(String),
    Local(usize),
    Arrive(String),
}

#[derive(Clone, Debug)]
enum Target {
    State(String),
    Output(usize),
    Local(usize),
}

#[derive(Clone, Debug)]
enum Stmt {
    Assign {
        target: Target,
        op: parse::Op,
        expr: Compiled,
    },
    Schedule {
        line: String,
        qty: Compiled,
        lag: Compiled,
    },
}

/// Compiled business logic. Every slot of every expression indexes `sources`.
#[derive(Clone, Debug)]
pub struct DeclaredBusinessLogic {
    stmts: Vec<(String, Stmt)>,
    sources: Vec<Source>,
    outputs: Vec<String>,
    locals: usize,
    action_fields: BTreeSet<String>,
}

impl DeclaredBusinessLogic {
    /// Compile `lines` against `scope`, reporting every problem.
    pub fn compile(lines: &[String], scope: &BusinessLogicScope) -> Result<Self, SpecError> {
        let mut problems = Vec::new();
        let mut raw = Vec::new();
        for (i, item) in lines.iter().enumerate() {
            let texts = parse::split(item);
            if texts.is_empty() {
                problems.push(format!("business_logic[{i}] is empty"));
            }
            for text in texts {
                let r = parse::statement(text);
                let r = r.map_err(|w| problems.push(format!("business_logic[{i}] `{text}`: {w}")));
                raw.push((i, text.to_string(), r.ok()));
            }
        }
        let mut cx = compile::Compiler::new(scope, raw.iter().filter_map(|(.., r)| r.as_ref()));
        let mut stmts = Vec::new();
        for (i, text, r) in raw {
            let mut found = Vec::new();
            if let Some(s) = r.and_then(|r| cx.statement(r, &mut found)) {
                stmts.push((text.clone(), s));
            }
            problems.extend(
                found
                    .into_iter()
                    .map(|w| format!("business_logic[{i}] `{text}`: {w}")),
            );
        }
        for (i, o) in scope.outputs.iter().enumerate() {
            if !cx.assigned_outputs.contains(&i) {
                problems.push(format!("business_logic: output `{o}` is never assigned"));
            }
        }
        // The step loop takes every line's arrivals each step; a line nothing reads would
        // drop them silently.
        for (line, _) in scope
            .state
            .iter()
            .filter(|(_, ty)| **ty == StateType::Delay)
        {
            if !cx.arrive_calls.contains_key(line) {
                problems.push(format!(
                    "business_logic: delay line `{line}` is never read; \
                     its arrivals need `{line}.arrive()`"
                ));
            }
        }
        if !problems.is_empty() {
            return Err(SpecError { problems });
        }
        Ok(Self {
            stmts,
            sources: cx.sources,
            outputs: scope.outputs.to_vec(),
            locals: cx.locals.len(),
            action_fields: cx.actions,
        })
    }

    /// Every action field the statements read (`action.x`, or a bare name assigned nowhere).
    pub fn action_fields(&self) -> &BTreeSet<String> {
        &self.action_fields
    }

    /// Run every statement in order over all rows of `state` at step `t`. State fields
    /// are updated in place, schedules go to `delays`, and the outputs are returned.
    pub fn run(
        &self,
        t: usize,
        state: &mut Frame,
        delays: &mut DelayLines,
        arrivals: &BTreeMap<String, Vec<f64>>,
        env: &BusinessLogicEnv,
    ) -> Result<Frame, BusinessLogicError> {
        let mut written = Written::new(state.len());
        self.run_steps(t, (state, delays), arrivals, env, &mut written)?;
        Ok(written.outputs)
    }

    /// [`DeclaredBusinessLogic::run`], a refused schedule kept apart.
    /// [`Self::run`], the outputs left in `written` (cleared first).
    pub(crate) fn run_steps(
        &self,
        t: usize,
        (state, delays): (&mut Frame, &mut DelayLines),
        arrivals: &BTreeMap<String, Vec<f64>>,
        env: &BusinessLogicEnv,
        written: &mut Written,
    ) -> Result<(), RunFailure> {
        let len = state.len();
        self.clear(written, len);
        for (text, stmt) in &self.stmts {
            let fail = |row, why| {
                RunFailure::Statement(BusinessLogicError {
                    statement: text.clone(),
                    row,
                    why,
                })
            };
            let view = View {
                state,
                written,
                outputs: &self.outputs,
                arrivals,
                env,
                len,
            };
            match stmt {
                Stmt::Assign { target, op, expr } => {
                    let v = self.eval(expr, &view).map_err(|w| fail(0, w))?;
                    let out = match target {
                        Target::State(n) => state
                            .get_mut(n)
                            .ok_or_else(|| fail(0, format!("no column for state `{n}`")))?,
                        Target::Output(i) => written.outputs.column_mut(&self.outputs[*i]),
                        Target::Local(i) => &mut written.locals[*i],
                    };
                    apply(out, &v, *op);
                }
                Stmt::Schedule { line, qty, lag } => {
                    let q = self.eval(qty, &view).map_err(|w| fail(0, w))?;
                    let l = self.eval(lag, &view).map_err(|w| fail(0, w))?;
                    schedule(delays, line, t, &q, &l).map_err(|(row, why)| {
                        RunFailure::Schedule {
                            statement: text.clone(),
                            line: line.clone(),
                            row,
                            why,
                        }
                    })?;
                }
            }
        }
        Ok(())
    }

    /// Every output and local back to 0, as each step starts.
    fn clear(&self, written: &mut Written, len: usize) {
        for name in &self.outputs {
            written.outputs.column_mut(name).fill(0.0);
        }
        (written.locals).resize_with(self.locals, || vec![0.0; len]);
        written.locals.iter_mut().for_each(|l| l.fill(0.0));
    }

    fn eval(&self, expr: &Compiled, view: &View) -> Result<Vec<f64>, String> {
        let mut cols: Vec<&[f64]> = vec![&[]; self.sources.len()];
        for &s in expr.slots() {
            let src = &self.sources[s];
            let col = (view.column(src)).ok_or_else(|| format!("no column for {src}"))?;
            if col.len() != view.len {
                return Err(format!(
                    "{src} has {} rows, expected {}",
                    col.len(),
                    view.len
                ));
            }
            cols[s] = col;
        }
        Ok(expr.eval_columns(&cols, view.len))
    }
}

/// Everything a statement may read, borrowed for one evaluation.
struct View<'v> {
    state: &'v Frame,
    written: &'v Written,
    /// The output names, by index.
    outputs: &'v [String],
    arrivals: &'v BTreeMap<String, Vec<f64>>,
    env: &'v BusinessLogicEnv<'v>,
    len: usize,
}

impl<'v> View<'v> {
    /// The source's column, if present.
    fn column(&self, src: &Source) -> Option<&'v [f64]> {
        let e = self.env;
        match src {
            Source::State(n) => self.state.get(n),
            Source::Input(n) => e.inputs.get(n),
            Source::Attribute(n) => e.attributes.get(n),
            Source::Parameter(n) => e.parameters.get(n),
            Source::Causal(n) => e.causal.get(n),
            Source::Action(n) => e.actions.get(n),
            Source::Output(i) => self.written.outputs.get(&self.outputs[*i]),
            Source::Local(i) => Some(&self.written.locals[*i]),
            Source::Arrive(l) => self.arrivals.get(l).map(Vec::as_slice),
        }
    }
}

/// How an error names the source.
impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Source::State(n) => write!(f, "state `{n}`"),
            Source::Input(n) => write!(f, "input `{n}`"),
            Source::Attribute(n) => write!(f, "attribute `{n}`"),
            Source::Parameter(n) => write!(f, "parameter `{n}`"),
            Source::Causal(n) => write!(f, "causal coefficient `{n}`"),
            Source::Action(n) => write!(f, "action `{n}`"),
            Source::Output(_) => write!(f, "an output"),
            Source::Local(_) => write!(f, "a local"),
            Source::Arrive(l) => write!(f, "arrivals of delay line `{l}`"),
        }
    }
}

fn apply(out: &mut [f64], v: &[f64], op: parse::Op) {
    let f = match op {
        parse::Op::Set => |_: f64, y: f64| y,
        parse::Op::Add => |x: f64, y: f64| x + y,
        parse::Op::Sub => |x: f64, y: f64| x - y,
    };
    out.iter_mut().zip(v).for_each(|(x, y)| *x = f(*x, *y));
}

/// `line.schedule(qty, after: lag)` on every row; a refusal names its row.
pub(crate) fn schedule(
    delays: &mut DelayLines,
    line: &str,
    t: usize,
    qty: &[f64],
    lag: &[f64],
) -> Result<(), (usize, String)> {
    for (row, (&q, &l)) in qty.iter().zip(lag).enumerate() {
        if !q.is_finite() {
            return Err((row, format!("quantity is {q}, not a finite number")));
        }
        if !l.is_finite() {
            return Err((row, format!("lag is {l}, not a finite number of steps")));
        }
        let steps = l.round();
        if steps < 1.0 {
            return Err((
                row,
                format!("lag {l} rounds to {steps} steps; it must be at least 1"),
            ));
        }
        let steps = steps as usize;
        if t.checked_add(steps).is_none() {
            return Err((row, format!("lag {l} is too many steps")));
        }
        delays
            .schedule(line, row, q, t, steps)
            .map_err(|e| (row, e.to_string()))?;
    }
    Ok(())
}
