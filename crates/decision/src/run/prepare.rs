//! Compile everything once and refuse what cannot run, before the module is called.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::{CODED_BUSINESS_LOGIC, RunInput};
use crate::DecisionError;
use crate::business_logic::{BusinessLogicScope, DeclaredBusinessLogic};
use crate::causal::CausalGraph;
use crate::expr::{self, Expr};
use crate::goal::Goal;
use crate::metrics::CompiledMetrics;
use crate::search::{Candidate, ParameterSpace, shared_held};
use crate::spec::{DecisionSpec, ParameterSpec, SearchMethod, SpecError};
use crate::step::{BusinessLogicImpl, StepPlan};

/// A hand override (or a per-entity value), resolved to the entity's index.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Held {
    pub entity: usize,
    pub parameter: String,
    pub value: f64,
}

/// Held rows resolved once (DE-05): per parameter, per entity index, the value of the
/// last row that holds it, so a lookup is constant time however many rows are held.
pub(super) struct HeldValues(BTreeMap<String, Vec<Option<f64>>>);

impl HeldValues {
    /// One pass over `rows`: a later row of an (entity, parameter) wins, and a row for an
    /// entity at or past `entities` holds nothing.
    pub fn resolve(rows: &[Held], entities: usize) -> Self {
        let mut out: BTreeMap<String, Vec<Option<f64>>> = BTreeMap::new();
        for h in rows {
            if !out.contains_key(&h.parameter) {
                out.insert(h.parameter.clone(), vec![None; entities]);
            }
            if let Some(v) = out.get_mut(&h.parameter).and_then(|c| c.get_mut(h.entity)) {
                *v = Some(h.value);
            }
        }
        Self(out)
    }

    /// Per entity index, `parameter`'s held value; `None` when no row holds it.
    pub fn column(&self, parameter: &str) -> Option<&[Option<f64>]> {
        self.0.get(parameter).map(Vec::as_slice)
    }

    pub fn get(&self, entity: usize, parameter: &str) -> Option<f64> {
        self.column(parameter)?.get(entity).copied().flatten()
    }
}

/// Everything compiled for one run.
pub(super) struct Prepared {
    declared: Option<DeclaredBusinessLogic>,
    pub causal: CausalGraph,
    metrics: CompiledMetrics,
    pub goal: Goal,
    /// Built around the live values; equal to
    /// `ParameterSpace::with_held(params, &shared_held(spec), &baseline)`, as a parameter
    /// `current` lacks takes its spec default in both. The search trace rebuilds it so.
    pub space: ParameterSpace,
    /// Every parameter: the live value, else the spec default.
    pub baseline: Candidate,
    /// Hand overrides, resolved: applied last, so they win.
    pub held: Vec<Held>,
    /// Per-entity live values (`RunInput::entity_live`), resolved.
    pub entity_live: Vec<Held>,
    /// What every candidate's rows carry besides its own values: the per-entity live
    /// values, then the hand overrides.
    pub fixed: Vec<Held>,
}

/// Each `measure:` metric, refused when the caller hands no sink to evaluate it over.
fn measure_sink(input: &RunInput) -> Vec<String> {
    let spec = input.spec;
    let why = match (input.rows.is_some(), spec.per_entity.is_empty()) {
        (false, _) => {
            "is evaluated by the platform over the simulated rows, and this run has \
                       nowhere to send them"
        }
        // The per-entity search scores each entity's own totals; a sink returns totals per
        // candidate and scenario only.
        (true, false) => {
            "cannot be used with `per_entity` parameters yet: their search \
                          scores each entity's own totals, which a measure sink does not return"
        }
        (true, true) => return vec![],
    };
    (spec.metrics.iter())
        .filter_map(|(name, m)| match m {
            crate::spec::MetricSpec::Measure(m) => {
                Some(format!("metrics.{name}: measure `{}` {why}", m.measure))
            }
            _ => None,
        })
        .collect()
}

fn refuse(problems: Vec<String>) -> Result<(), DecisionError> {
    match problems.is_empty() {
        true => Ok(()),
        false => Err(SpecError { problems }.into()),
    }
}

pub(super) fn prepare(input: &RunInput) -> Result<Prepared, DecisionError> {
    let spec = input.spec;
    // A spec built in code never went through `parse`.
    crate::spec::validate(spec)?;
    if input.entities.is_empty() {
        return Err(DecisionError::NoEntities);
    }
    refuse(wiring(input))?;
    refuse(measure_sink(input))?;
    live_in_bounds(spec, input.current.as_ref())?;
    let (declared, metrics) = compile_logic(input)?;
    let causal = CausalGraph::compile(spec, &input.external_coefficients, &BTreeMap::new())?;
    let names: Vec<String> = spec.metrics.keys().cloned().collect();
    let goal = Goal::compile(&spec.goal, &spec.constraints, &names)?;
    let (held, entity_live) = held_rows(input)?;
    let fixed: Vec<Held> = entity_live.iter().chain(&held).cloned().collect();
    let current = input.current.clone().unwrap_or_default();
    let space = ParameterSpace::with_held(&spec.parameters, &shared_held(spec), &current);
    let mut baseline = space.defaults();
    baseline.extend(current);
    Ok(Prepared {
        declared,
        causal,
        metrics,
        goal,
        space,
        baseline,
        held,
        entity_live,
        fixed,
    })
}

/// The declared business logic, compiled, and the metrics compiled against the actions it
/// and the metrics read.
fn compile_logic(
    input: &RunInput,
) -> Result<(Option<DeclaredBusinessLogic>, CompiledMetrics), DecisionError> {
    let spec = input.spec;
    let attributes: Vec<String> = input.initial.attributes.names().map(String::from).collect();
    let declared = (spec.business_logic.as_ref())
        .map(|lines| compile_declared(spec, lines, &attributes))
        .transpose()?;
    // A metric may read any `action.<x>` a policy sets, not only those the declared logic
    // reads; one no policy sets is a module error at its step, as for an action edge.
    let mut actions = metric_action_reads(spec);
    if let Some(d) = &declared {
        actions.extend(d.action_fields().iter().cloned());
    }
    let metrics = CompiledMetrics::compile_with(spec, &actions, &attributes)?;
    Ok((declared, metrics))
}

/// The hand overrides and the per-entity live values of the run's entities, resolved to
/// rows; a live value for an entity outside the run (a backtest's subset) is not this run's.
fn held_rows(input: &RunInput) -> Result<(Vec<Held>, Vec<Held>), DecisionError> {
    // Each entity's index, built once: a scan per row was quadratic in entities (DE-05).
    // The first of a repeated name, as `position` found it (`wiring` refuses repeats).
    let mut index = HashMap::with_capacity(input.entities.len());
    for (i, e) in input.entities.iter().enumerate() {
        index.entry(e.as_str()).or_insert(i);
    }
    let held = resolve_rows(input.spec, &index, &input.overrides, "override")?;
    let in_run: Vec<super::Override> = (input.entity_live.iter())
        .filter(|o| index.contains_key(o.entity.as_str()))
        .cloned()
        .collect();
    let entity_live = resolve_rows(input.spec, &index, &in_run, "per-entity live value")?;
    refuse(entity_live_problems(input.spec, &entity_live))?;
    Ok((held, entity_live))
}

/// A per-entity live value only for a `per_entity` parameter, within its live bounds.
/// Why the engine would refuse `value` as one entity's live value of `parameter`: the
/// check a run makes on every per-entity live row, for a writer to make before storing one.
pub fn entity_live_problem(spec: &DecisionSpec, parameter: &str, value: f64) -> Option<String> {
    let held = Held {
        entity: 0,
        parameter: parameter.to_string(),
        value,
    };
    entity_live_problems(spec, &[held]).into_iter().next()
}

/// Why the engine would refuse `value` as a hand override of `parameter`: it must be a
/// parameter, and a value of its type (an override is exempt from bounds and from
/// `per_entity`). The check a writer makes before storing one.
pub fn override_problem(spec: &DecisionSpec, parameter: &str, value: f64) -> Option<String> {
    match spec.parameters.get(parameter) {
        None => Some(format!("`{parameter}` is not a parameter")),
        Some(p) => value_problem(p, value).map(|why| format!("`{parameter}` = {value} {why}")),
    }
}

fn entity_live_problems(spec: &DecisionSpec, rows: &[Held]) -> Vec<String> {
    let mut problems = vec![];
    for h in rows {
        if !spec.per_entity.contains(&h.parameter) {
            problems.push(format!(
                "per-entity live value for `{}`, which is not `per_entity`",
                h.parameter
            ));
            continue;
        }
        let one = Candidate::from([(h.parameter.clone(), h.value)]);
        if let Err(DecisionError::LiveOutOfBounds(bad)) = live_in_bounds(spec, Some(&one)) {
            problems.extend(bad.iter().map(|b| {
                format!(
                    "per-entity live value `{}` = {} is outside [{}, {}]",
                    b.parameter, b.value, b.min, b.max
                )
            }));
        }
    }
    problems
}

impl Prepared {
    /// The step plan over `causal` (the run's own, or one with an edge pinned).
    pub fn plan<'p>(
        &'p self,
        spec: &'p DecisionSpec,
        causal: &'p CausalGraph,
        rows: Option<&'p dyn crate::rows::RowSinks>,
    ) -> StepPlan<'p> {
        StepPlan {
            rows,
            spec,
            business_logic: match &self.declared {
                Some(d) => BusinessLogicImpl::Declared(d),
                None => BusinessLogicImpl::Coded(CODED_BUSINESS_LOGIC),
            },
            causal,
            metrics: &self.metrics,
        }
    }

    /// The baseline, then each of `given` completed from it; unknown names and values a
    /// parameter cannot take are refused.
    pub fn with_baseline(
        &self,
        spec: &DecisionSpec,
        given: &[Candidate],
    ) -> Result<Vec<Candidate>, DecisionError> {
        let mut problems = vec![];
        for (i, c) in given.iter().enumerate() {
            problems.extend(values(spec, &format!("candidates[{i}]"), c));
        }
        refuse(problems)?;
        let complete = |c: &Candidate| {
            let mut full = self.baseline.clone();
            full.extend(c.iter().map(|(k, v)| (k.clone(), *v)));
            full
        };
        Ok(std::iter::once(self.baseline.clone())
            .chain(given.iter().map(complete))
            .collect())
    }
}

/// Entities, input sources and the live parameters, checked against the spec.
fn wiring(input: &RunInput) -> Vec<String> {
    let spec = input.spec;
    let mut problems = vec![];
    let mut seen = BTreeSet::new();
    for e in &input.entities {
        if !seen.insert(e) {
            problems.push(format!("entity `{e}` is listed twice"));
        }
    }
    for name in spec.inputs.keys() {
        if !input.inputs.contains_key(name) {
            problems.push(format!("inputs: no source supplied for `{name}`"));
        }
    }
    for name in input.inputs.keys() {
        if !spec.inputs.contains_key(name) {
            problems.push(format!(
                "inputs: a source was supplied for `{name}`, which the spec does not declare"
            ));
        }
    }
    if let Some(c) = &input.current {
        problems.extend(values(spec, "current parameters", c));
    }
    problems
}

/// A live number or int outside its bounds (the control schema's, not a narrowed search range) refuses the run, every violation listed.
fn live_in_bounds(spec: &DecisionSpec, current: Option<&Candidate>) -> Result<(), DecisionError> {
    let bad: Vec<crate::LiveOutOfBounds> = (current.into_iter().flatten())
        .filter_map(|(name, &value)| {
            let (min, max) = match (spec.live_bounds.get(name), spec.parameters.get(name)?) {
                (Some(&b), _) => b,
                (None, ParameterSpec::Number { min, max, .. }) => (*min, *max),
                (None, ParameterSpec::Int { min, max, .. }) => (*min as f64, *max as f64),
                _ => return None,
            };
            (value < min || value > max).then(|| crate::LiveOutOfBounds {
                parameter: name.clone(),
                value,
                min,
                max,
            })
        })
        .collect();
    match bad.is_empty() {
        true => Ok(()),
        false => Err(DecisionError::LiveOutOfBounds(bad)),
    }
}

/// Every name a parameter, every value one it can take.
fn values(spec: &DecisionSpec, what: &str, c: &Candidate) -> Vec<String> {
    c.iter()
        .filter_map(|(name, &v)| match spec.parameters.get(name) {
            None => Some(format!("{what}: `{name}` is not a parameter")),
            Some(p) => value_problem(p, v).map(|why| format!("{what}: `{name}` = {v} {why}")),
        })
        .collect()
}

/// Why `v` is not an encoded value of `p` (bool 0/1, enum index, whole int, finite).
/// Bounds are checked separately (`live_in_bounds`) for live values; overrides are not.
fn value_problem(p: &ParameterSpec, v: f64) -> Option<&'static str> {
    let whole = v.is_finite() && v.fract() == 0.0;
    match p {
        _ if !v.is_finite() => Some("is not a finite number"),
        ParameterSpec::Number { .. } => None,
        ParameterSpec::Int { .. } if !whole => Some("is not a whole number"),
        ParameterSpec::Bool { .. } if v != 0.0 && v != 1.0 => Some("is not 0 or 1"),
        ParameterSpec::Enum { values, .. } if !whole || v < 0.0 || v >= values.len() as f64 => {
            Some("is not an index into the enum's values")
        }
        _ => None,
    }
}

fn compile_declared(
    spec: &DecisionSpec,
    lines: &[String],
    attributes: &[String],
) -> Result<DeclaredBusinessLogic, SpecError> {
    let inputs: Vec<String> = spec.inputs.keys().cloned().collect();
    let parameters: Vec<String> = spec.parameters.keys().cloned().collect();
    let causal: Vec<String> = spec.causal.iter().map(|(n, _)| n.clone()).collect();
    let scope = BusinessLogicScope {
        state: &spec.state,
        inputs: &inputs,
        outputs: &spec.outputs,
        attributes,
        parameters: &parameters,
        causal: &causal,
    };
    DeclaredBusinessLogic::compile(lines, &scope)
}

/// The `action.<x>` the metrics name: with coded business logic, the only action fields
/// known before run time.
fn metric_action_reads(spec: &DecisionSpec) -> BTreeSet<String> {
    fn walk(e: &Expr, out: &mut BTreeSet<String>) {
        match e {
            Expr::Ref(p) if p.scope.as_deref() == Some("action") => {
                out.insert(p.name.clone());
            }
            Expr::Neg(a) => walk(a, out),
            Expr::Bin(_, a, b) | Expr::Cmp(_, a, b) => {
                walk(a, out);
                walk(b, out);
            }
            Expr::Call(_, args) => args.iter().for_each(|a| walk(a, out)),
            Expr::Num(_) | Expr::Ref(_) => {}
        }
    }
    let mut out = BTreeSet::new();
    for m in spec.metrics.values() {
        if let Some(Ok(e)) = m.expression().map(expr::parse) {
            walk(&e, &mut out);
        }
    }
    out
}

/// Each row resolved to its entity's index; an unknown entity or parameter refused.
fn resolve_rows(
    spec: &DecisionSpec,
    index: &HashMap<&str, usize>,
    rows: &[super::Override],
    what: &str,
) -> Result<Vec<Held>, DecisionError> {
    let mut held = Vec::with_capacity(rows.len());
    for o in rows {
        let entity = index.get(o.entity.as_str()).copied();
        let (Some(entity), Some(p)) = (entity, spec.parameters.get(&o.parameter)) else {
            return Err(DecisionError::UnknownOverride {
                entity: o.entity.clone(),
                parameter: o.parameter.clone(),
            });
        };
        if let Some(why) = value_problem(p, o.value) {
            let at = format!(
                "{what} `{}`.`{}` = {} {why}",
                o.entity, o.parameter, o.value
            );
            return Err(SpecError { problems: vec![at] }.into());
        }
        held.push(Held {
            entity,
            parameter: o.parameter.clone(),
            value: o.value,
        });
    }
    Ok(held)
}

/// An explicit `grid` evaluates every candidate; refused when that exceeds `budget`.
pub(super) fn check_grid(spec: &DecisionSpec, space: &ParameterSpace) -> Result<(), DecisionError> {
    let (size, budget) = (space.size(), spec.search.budget);
    if spec.search.method == SearchMethod::Grid && size > budget as u128 {
        return refuse(vec![format!(
            "search.method grid enumerates {size} candidates, over search.budget {budget}; \
             raise the budget or use halving"
        )]);
    }
    Ok(())
}

/// Candidate runs on every scenario that `optimize` makes at most: the search's
/// `min(budget, size)` (the grid's `size` once [`check_grid`] passed; halving's `n0`), at
/// least the baseline, plus four edge-sensitivity re-runs per ranged edge (the best and the
/// baseline, each pinned low and high; two when they are the same candidate, but the bound
/// is taken before the search says which), plus, when detail is kept, the baseline and the
/// top candidates re-run.
pub(super) fn optimize_candidates(
    spec: &DecisionSpec,
    space: &ParameterSpace,
    keep_detail: bool,
) -> u64 {
    let n = space.size().min(spec.search.budget as u128).max(1);
    let search = u64::try_from(n).unwrap_or(u64::MAX);
    let edges = super::results::ranged_edges(spec).count() as u64;
    // Kept detail re-runs the baseline and at most `top_k` of the search's candidates.
    let detail = match keep_detail {
        true => 1 + (spec.search.top_k as u64).min(search),
        false => 0,
    };
    // The best-vs-baseline test re-scores the baseline and the top on fresh scenarios.
    let holdout = 1 + (spec.search.top_k as u64).min(search);
    search
        .saturating_add(edges.saturating_mul(4))
        .saturating_add(detail)
        .saturating_add(holdout)
}

/// Entities × scenarios × steps × `candidates` against `max_cells`. A product past
/// `u64::MAX` is refused whatever the budget, reported as `cells: u64::MAX`.
pub(super) fn check_budget(input: &RunInput, candidates: u64) -> Result<(), DecisionError> {
    let entities = input.entities.len() as u64;
    let scenarios = u64::from(input.spec.scenarios);
    let steps = u64::try_from(input.spec.horizon.length).unwrap_or(u64::MAX);
    let cells = [scenarios, steps, candidates]
        .into_iter()
        .try_fold(entities, u64::checked_mul);
    let max_cells = input.budgets.max_cells;
    if let Some(c) = cells
        && c <= max_cells
    {
        return Ok(());
    }
    Err(DecisionError::OverBudget {
        entities,
        scenarios,
        steps,
        candidates,
        cells: cells.unwrap_or(u64::MAX),
        max_cells,
    })
}
