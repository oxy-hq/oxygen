//! Name resolution for declared business logic: every name a statement reads or writes
//! becomes a `Source` slot or a `Target`, and every refusal is collected.

use std::collections::{BTreeMap, BTreeSet};

use super::parse::{Op, RawStmt};
use super::{BusinessLogicScope, Source, Stmt};
use crate::expr::{CallSet, Compiled, Expr, Path, compile};
use crate::spec::StateType;

mod arrive;
mod targets;

/// Scope of the synthetic `Ref` a `line.arrive()` call is rewritten to. The lexer
/// cannot produce `#`, so no written name collides with it.
const ARRIVE: &str = "#arrive";

const SCOPES: [&str; 7] = [
    "action",
    "state",
    "inputs",
    "outputs",
    "attributes",
    "parameters",
    "causal",
];

pub(super) struct Compiler<'s> {
    scope: &'s BusinessLogicScope<'s>,
    /// Bare names assigned with `=` anywhere in the list: locals, never action fields.
    assigned_somewhere: BTreeSet<String>,
    pub(super) sources: Vec<Source>,
    pub(super) locals: Vec<String>,
    pub(super) assigned_outputs: BTreeSet<usize>,
    pub(super) actions: BTreeSet<String>,
    pub(super) arrive_calls: BTreeMap<String, usize>,
}

impl<'s> Compiler<'s> {
    pub(super) fn new<'r>(
        scope: &'s BusinessLogicScope<'s>,
        raw: impl Iterator<Item = &'r RawStmt>,
    ) -> Self {
        let assigned_somewhere = raw
            .filter_map(|r| match r {
                RawStmt::Assign {
                    target: Path { scope: None, name },
                    op: Op::Set,
                    ..
                } => Some(name.clone()),
                _ => None,
            })
            .collect();
        Self {
            scope,
            assigned_somewhere,
            sources: vec![],
            locals: vec![],
            assigned_outputs: BTreeSet::new(),
            actions: BTreeSet::new(),
            arrive_calls: BTreeMap::new(),
        }
    }

    /// One statement; its problems are appended to `problems`.
    pub(super) fn statement(&mut self, raw: RawStmt, problems: &mut Vec<String>) -> Option<Stmt> {
        match raw {
            RawStmt::Assign { target, op, expr } => {
                // The right side first: `x = x + 1` reads `x` before this assignment.
                let expr = self.expr(&expr).map_err(|w| problems.push(w)).ok();
                let target = self.target(&target, op).map_err(|w| problems.push(w)).ok();
                Some(Stmt::Assign {
                    target: target?,
                    op,
                    expr: expr?,
                })
            }
            RawStmt::Schedule { line, qty, lag } => {
                let ok = self.delay_line(&line).map_err(|w| problems.push(w)).is_ok();
                let qty = self.expr(&qty).map_err(|w| problems.push(w)).ok();
                let lag = self.expr(&lag).map_err(|w| problems.push(w)).ok();
                ok.then_some(())?;
                Some(Stmt::Schedule {
                    line,
                    qty: qty?,
                    lag: lag?,
                })
            }
        }
    }

    fn expr(&mut self, e: &Expr) -> Result<Compiled, String> {
        let e = self.arrive(e)?;
        let mut why = None;
        let mut resolve = |p: &Path| match self.read(p) {
            Ok(src) => Some(self.slot(src)),
            Err(w) => {
                why.get_or_insert(w);
                None
            }
        };
        let compiled = compile(&e, CallSet::Arith, &mut resolve);
        compiled.map_err(|err| why.unwrap_or_else(|| err.to_string()))
    }

    fn slot(&mut self, src: Source) -> usize {
        self.sources
            .iter()
            .position(|s| *s == src)
            .unwrap_or_else(|| {
                self.sources.push(src);
                self.sources.len() - 1
            })
    }

    /// A read-only name (input, attribute, parameter, causal coefficient), optionally
    /// only from the one scope `only` names. Returns its kind and source.
    fn lookup(&self, n: &str, only: Option<&str>) -> Option<(&'static str, Source)> {
        let s = self.scope;
        let lists = [
            (
                s.inputs,
                "inputs",
                "input",
                Source::Input as fn(String) -> Source,
            ),
            (s.attributes, "attributes", "attribute", Source::Attribute),
            (s.parameters, "parameters", "parameter", Source::Parameter),
            (s.causal, "causal", "causal coefficient", Source::Causal),
        ];
        let (.., kind, make) = lists
            .into_iter()
            .find(|(xs, sc, ..)| only.is_none_or(|o| o == *sc) && xs.iter().any(|x| x == n))?;
        Some((kind, make(n.to_string())))
    }

    fn state_field(&self, n: &str) -> Option<Result<String, String>> {
        Some(match self.scope.state.get(n)? {
            StateType::Delay => Err(format!(
                "delay line `{n}` changes only through `{n}.schedule(qty, after: lag)` \
                 and is read only through `{n}.arrive()`"
            )),
            StateType::Int | StateType::Number => Ok(n.to_string()),
        })
    }

    fn output_read(&self, n: &str) -> Option<Result<Source, String>> {
        let i = self.scope.outputs.iter().position(|o| o == n)?;
        Some(match self.assigned_outputs.contains(&i) {
            true => Ok(Source::Output(i)),
            false => Err(format!("reads output `{n}` before it is assigned")),
        })
    }

    fn read(&mut self, p: &Path) -> Result<Source, String> {
        let n = p.name.as_str();
        let miss = || unknown(p);
        match p.scope.as_deref() {
            None => self.bare(n),
            Some(ARRIVE) => Ok(Source::Arrive(n.to_string())),
            Some("action") => {
                self.actions.insert(n.to_string());
                Ok(Source::Action(n.to_string()))
            }
            Some("state") => self.state_field(n).ok_or_else(miss)?.map(Source::State),
            Some("outputs") => self.output_read(n).ok_or_else(miss)?,
            Some(sc) => self
                .lookup(n, Some(sc))
                .map(|(_, src)| src)
                .ok_or_else(miss),
        }
    }

    /// Bare names, in order: state field, input, output, attribute, parameter, causal
    /// coefficient, local; a name assigned nowhere in the list is an action field.
    fn bare(&mut self, n: &str) -> Result<Source, String> {
        if let Some(r) = self.state_field(n) {
            return r.map(Source::State);
        }
        if let Some((_, src)) = self.lookup(n, Some("inputs")) {
            return Ok(src);
        }
        if let Some(r) = self.output_read(n) {
            return r;
        }
        if let Some((_, src)) = self.lookup(n, None) {
            return Ok(src);
        }
        if let Some(i) = self.locals.iter().position(|l| l == n) {
            return Ok(Source::Local(i));
        }
        if self.assigned_somewhere.contains(n) {
            return Err(format!("reads local `{n}` before it is assigned"));
        }
        self.actions.insert(n.to_string());
        Ok(Source::Action(n.to_string()))
    }
}

fn not_assigned(n: &str, op: Op) -> String {
    format!(
        "`{n}` is not assigned before `{n} {}`; start it with `{n} = ..`",
        op.text()
    )
}

fn unknown(p: &Path) -> String {
    match p.scope.as_deref() {
        Some(sc) if SCOPES.contains(&sc) => format!("unknown name `{}` in `{sc}`", p.name),
        Some(sc) => format!(
            "unknown name `{sc}.{}`; scopes are {}",
            p.name,
            SCOPES.join(", ")
        ),
        None => format!("unknown name `{}`", p.name),
    }
}
